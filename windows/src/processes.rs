//! Кто сколько занимает: процессор, память, видеокарта, чтение и запись по программам, как в Диспетчере задач.
//! Сетевой трафик по процессам Windows отдаёт только администратору, поэтому его здесь нет.

use crate::apps;
use parking_lot::Mutex;
use serde::Serialize;
use std::{
    collections::HashMap,
    env,
    mem::size_of,
    slice,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use windows::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation},
    Win32::{
        Foundation::STATUS_INFO_LENGTH_MISMATCH,
        System::{
            Performance::{
                PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCollectQueryData,
                PdhGetFormattedCounterArrayW, PdhOpenQueryW,
            },
            WindowsProgramming::SYSTEM_PROCESS_INFORMATION,
        },
    },
    core::w,
};

/// Все процессы одной программы вместе: у браузера их десятки, по отдельности они ни о чём не говорят.
#[derive(Clone, Serialize)]
pub struct Program {
    /// Имя из сведений о файле, например «Google Chrome».
    pub name: String,
    pub file: String,
    pub count: u32,
    /// Доля всего процессора, проценты.
    pub cpu: f64,
    /// Память, которой пользуется только эта программа, байты.
    pub memory: u64,
    pub gpu: f64,
    /// Чтение и запись, байт в секунду.
    pub io: f64,
}

/// Номер процесса вместе со временем запуска: сам номер Windows использует повторно.
type Key = (u32, i64);

#[derive(Default)]
pub struct Processes {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    programs: Arc<Vec<Program>>,
    counters: Option<(Instant, HashMap<Key, Process>)>,
    gpu: Option<Gpu>,
    /// Имена не меняются, пока процесс жив, поэтому читаются с диска один раз.
    names: HashMap<Key, String>,
}

struct Process {
    file: String,
    memory: u64,
    /// Накопительные счётчики: время процессора по 100 нс, прочитанные и записанные байты.
    cpu: i64,
    io: i64,
}

impl Processes {
    /// Блокирует поток: первый снимок после паузы занимает полсекунды, иначе загрузка была бы средней за всю паузу.
    pub fn list(&self) -> Arc<Vec<Program>> {
        let state = &mut *self.state.lock();
        let age = state.counters.as_ref().map(|(at, _)| at.elapsed());
        if age.is_some_and(|age| age < Duration::from_secs(1)) {
            return state.programs.clone();
        }
        let gpu = state.gpu.get_or_insert_with(Gpu::open);
        let (before_at, before) = match state.counters.take() {
            Some(counters) if age.is_some_and(|age| age < Duration::from_secs(6)) => counters,
            _ => {
                gpu.load();
                let baseline = (Instant::now(), read());
                thread::sleep(Duration::from_millis(500));
                baseline
            }
        };
        let (at, now) = (Instant::now(), read());
        let gpu = gpu.load();
        let seconds = (at - before_at).as_secs_f64();
        let cores = thread::available_parallelism().map_or(1.0, |n| n.get() as f64);

        let system = env::var("SystemRoot").unwrap_or_default();
        state.names.retain(|key, _| now.contains_key(key));
        let mut programs = HashMap::<(String, String), Program>::new();
        for (key, process) in &now {
            let name = state.names.entry(*key).or_insert_with(|| {
                // Где лежат системные процессы, Windows говорит только администратору, но почти все они из System32.
                let path = apps::image_path(key.0).unwrap_or_else(|| format!(r"{system}\System32\{}", process.file));
                let description = apps::version_string(&path, "FileDescription");
                description.unwrap_or_else(|| process.file.trim_end_matches(".exe").to_owned())
            });
            let program = programs.entry((name.clone(), process.file.to_lowercase())).or_insert_with(|| Program {
                name: name.clone(),
                file: process.file.clone(),
                count: 0,
                cpu: 0.0,
                memory: 0,
                gpu: 0.0,
                io: 0.0,
            });
            // У процесса, запущенного после прошлого снимка, весь счёт с нуля и есть прирост.
            let (cpu, io) = before.get(key).map_or((0, 0), |then| (then.cpu, then.io));
            program.count += 1;
            program.memory += process.memory;
            program.cpu += (process.cpu - cpu).max(0) as f64 / 1e7 / seconds / cores * 100.0;
            program.io += (process.io - io).max(0) as f64 / seconds;
            program.gpu += gpu.get(&key.0).copied().unwrap_or(0.0);
        }
        let mut programs: Vec<Program> = programs.into_values().collect();
        for program in &mut programs {
            (program.cpu, program.gpu) = (program.cpu.min(100.0), program.gpu.min(100.0));
        }
        programs.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)));
        state.programs = Arc::new(programs);
        state.counters = Some((at, now));
        state.programs.clone()
    }
}

/// Все процессы системы одним вызовом, без прав администратора и без открытия каждого процесса.
fn read() -> HashMap<Key, Process> {
    let mut size = 1 << 20;
    let mut buffer: Vec<u64>;
    loop {
        buffer = vec![0; size as usize / 8];
        match unsafe { NtQuerySystemInformation(SystemProcessInformation, buffer.as_mut_ptr().cast(), size, &mut size) } {
            status if status.is_ok() => break,
            // Процессов стало больше: берём с запасом, за время повтора могли появиться ещё.
            STATUS_INFO_LENGTH_MISMATCH => size = (size + 64 * 1024) & !7,
            _ => return HashMap::new(),
        }
    }
    let mut found = HashMap::new();
    let mut next = buffer.as_ptr().cast::<u8>();
    loop {
        let raw = unsafe { &*next.cast::<SYSTEM_PROCESS_INFORMATION>() };
        // Незадокументированные поля стоят на этих местах со времён Vista: память, время запуска, время процессора.
        let field = |index: usize| i64::from_ne_bytes(raw.Reserved1[index * 8..][..8].try_into().expect("восемь байт"));
        let (memory, started, user, kernel) = (field(0), field(3), field(4), field(5));
        let (read, written) = (raw.Reserved7[3], raw.Reserved7[4]);
        let pid = raw.UniqueProcessId.0 as u32;
        // Ноль — не процесс, а простой процессора.
        if pid != 0 {
            let name = match raw.ImageName.Buffer.is_null() {
                true => &[],
                false => unsafe { slice::from_raw_parts(raw.ImageName.Buffer.0, raw.ImageName.Length as usize / 2) },
            };
            let process = Process { file: String::from_utf16_lossy(name), memory: memory as u64, cpu: user + kernel, io: read + written };
            found.insert((pid, started), process);
        }
        if raw.NextEntryOffset == 0 {
            return found;
        }
        next = unsafe { next.add(raw.NextEntryOffset as usize) };
    }
}

/// Загрузка видеокарты по процессам: те же счётчики, что у Диспетчера задач. Пустая, если Windows их не даёт.
struct Gpu {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

// Дескрипторы PDH не привязаны к потоку, а обращаются к ним только под замком.
unsafe impl Send for Gpu {}

impl Gpu {
    fn open() -> Self {
        let (mut query, mut counter) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
        unsafe {
            PdhOpenQueryW(None, 0, &mut query);
            PdhAddEnglishCounterW(query, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut counter);
        }
        Self { query, counter }
    }

    /// Проценты с прошлого вызова по номеру процесса: самый занятый узел (3D, видео, копирование).
    fn load(&self) -> HashMap<u32, f64> {
        let mut load = HashMap::<u32, f64>::new();
        let (mut size, mut count) = (0, 0);
        unsafe {
            PdhCollectQueryData(self.query);
            PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
            let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
            let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if size == 0 || PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 {
                return load;
            }
            debug_assert!(count as usize * size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() <= size as usize);
            for item in slice::from_raw_parts(items, count as usize) {
                // pid_1234_luid_0x00000000_0x0000D1B5_phys_0_eng_0_engtype_3D
                let name = item.szName.to_string().unwrap_or_default();
                if let Some(pid) = name.split('_').nth(1).and_then(|pid| pid.parse().ok()) {
                    let busiest = load.entry(pid).or_default();
                    *busiest = busiest.max(item.FmtValue.Anonymous.doubleValue);
                }
            }
        }
        load
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_process_is_measured() {
        let processes = Processes::default();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker = stop.clone();
        // Одно ядро занято целиком: его доля известна заранее.
        let spinning = thread::spawn(move || while !worker.load(std::sync::atomic::Ordering::Relaxed) {});
        let list = processes.list();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        spinning.join().unwrap();

        let file = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_lowercase();
        let own = list.iter().find(|p| p.file.to_lowercase() == file).expect("собственный процесс в списке");
        let core = 100.0 / thread::available_parallelism().unwrap().get() as f64;
        assert!((core * 0.5..=100.0).contains(&own.cpu), "{} при доле ядра {core}", own.cpu);
        assert!(own.memory > 1 << 20 && own.count >= 1);
        assert!(list.iter().all(|p| (0.0..=100.0).contains(&p.cpu) && (0.0..=100.0).contains(&p.gpu) && p.io >= 0.0 && !p.name.is_empty()));
        assert!(list.iter().map(|p| p.cpu).sum::<f64>() < 101.0);
        assert!(Arc::ptr_eq(&list, &processes.list()), "повторный запрос берётся из кэша");
        let services: Vec<_> = list.iter().filter(|p| p.file == "svchost.exe").collect();
        assert!(services.len() == 1 && services[0].name != "svchost", "чужие процессы тоже названы и сложены вместе");
        println!("программ {}, процессов {}", list.len(), list.iter().map(|p| p.count).sum::<u32>());
    }
}
