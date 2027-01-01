//! Показатели компьютера. Видеокарты читаются через D3DKMT, как в Диспетчере задач:
//! это работает с любым производителем, без своих драйверов и прав администратора.
//! Температуру процессора Windows обычным программам не отдаёт, поэтому она всегда `None`.

use crate::clock;
use parking_lot::Mutex;
use serde::Serialize;
use std::{
    ffi::c_void,
    mem::size_of,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use windows::{
    Wdk::Graphics::Direct3D::{
        D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTERINFO, D3DKMT_ADAPTERREGISTRYINFO, D3DKMT_ADAPTERTYPE, D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2,
        D3DKMT_QUERYADAPTERINFO, D3DKMT_QUERYSTATISTICS, D3DKMT_QUERYSTATISTICS_ADAPTER, D3DKMT_QUERYSTATISTICS_NODE,
        D3DKMT_QUERYSTATISTICS_QUERY_NODE, D3DKMTCloseAdapter, D3DKMTEnumAdapters2, D3DKMTQueryAdapterInfo, D3DKMTQueryStatistics,
        KMTQAITYPE_ADAPTERPERFDATA, KMTQAITYPE_ADAPTERREGISTRYINFO, KMTQAITYPE_ADAPTERTYPE, KMTQUERYADAPTERINFOTYPE,
    },
    Win32::{
        Foundation::{FILETIME, LUID},
        System::{
            SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::GetSystemTimes,
        },
    },
};
use windows_registry::LOCAL_MACHINE;

#[derive(Clone, Serialize)]
pub struct Metrics {
    pub id: String,
    pub name: String,
    pub load: Option<f64>,
    pub temperature: Option<f64>,
}

#[derive(Clone, Serialize)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub used: u64,
    pub usage: f64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub sampled_at: String,
    pub cpu: Metrics,
    pub gpus: Vec<Metrics>,
    pub memory: Option<Memory>,
    pub uptime_seconds: u64,
}

/// Один снимок на всех: телефоны и окно приложения делят общий кэш.
#[derive(Default)]
pub struct Monitor {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    sample: Option<Arc<Sample>>,
    counters: Option<Counters>,
}

/// Накопительные счётчики: загрузка получается из разницы двух снимков.
struct Counters {
    at: Instant,
    cpu_idle: u64,
    cpu_total: u64,
    gpus: Vec<Gpu>,
}

struct Gpu {
    id: String,
    name: String,
    temperature: Option<f64>,
    /// Время работы каждого узла (3D, копирование, видео) в единицах по 100 нс.
    nodes: Vec<i64>,
}

impl Monitor {
    /// Блокирует поток: первый снимок после паузы занимает 200 мс, иначе загрузка была бы средней за всю паузу.
    pub fn sample(&self) -> Arc<Sample> {
        let mut state = self.state.lock();
        let age = state.counters.as_ref().map(|c| c.at.elapsed());
        if let (Some(sample), Some(age)) = (&state.sample, age)
            && age < Duration::from_secs(1)
        {
            return sample.clone();
        }
        let previous = match state.counters.take() {
            Some(counters) if counters.at.elapsed() < Duration::from_secs(6) => counters,
            _ => {
                let baseline = Counters::read();
                thread::sleep(Duration::from_millis(200));
                baseline
            }
        };
        let current = Counters::read();
        let sample = Arc::new(Sample {
            sampled_at: clock::now_iso(),
            cpu: Metrics { id: "cpu".into(), name: cpu_name(), load: current.cpu_load(&previous), temperature: None },
            gpus: current.gpus.iter().map(|gpu| gpu.metrics(&previous, current.at - previous.at)).collect(),
            memory: memory(),
            uptime_seconds: unsafe { GetTickCount64() } / 1000,
        });
        state.sample = Some(sample.clone());
        state.counters = Some(current);
        sample
    }
}

impl Counters {
    fn read() -> Self {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        let _ = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) };
        Self {
            at: Instant::now(),
            cpu_idle: clock::ticks(idle),
            // Время ядра уже включает простой.
            cpu_total: clock::ticks(kernel) + clock::ticks(user),
            gpus: gpus(),
        }
    }

    fn cpu_load(&self, previous: &Self) -> Option<f64> {
        let total = self.cpu_total.checked_sub(previous.cpu_total).filter(|&t| t > 0)?;
        let idle = self.cpu_idle.checked_sub(previous.cpu_idle)?;
        Some((100.0 * (1.0 - idle as f64 / total as f64)).clamp(0.0, 100.0))
    }
}

impl Gpu {
    /// Загрузка видеокарты равна загрузке самого занятого узла.
    fn metrics(&self, previous: &Counters, elapsed: Duration) -> Metrics {
        let before = previous.gpus.iter().find(|gpu| gpu.id == self.id);
        let busiest = before.and_then(|before| self.nodes.iter().zip(&before.nodes).map(|(now, then)| now - then).max());
        Metrics {
            id: self.id.clone(),
            name: self.name.clone(),
            load: busiest.map(|busy| (100.0 * busy as f64 / (elapsed.as_nanos() as f64 / 100.0)).clamp(0.0, 100.0)),
            temperature: self.temperature,
        }
    }
}

fn gpus() -> Vec<Gpu> {
    let mut adapters = [D3DKMT_ADAPTERINFO::default(); 16];
    let mut list = D3DKMT_ENUMADAPTERS2 { NumAdapters: adapters.len() as u32, pAdapters: adapters.as_mut_ptr() };
    if unsafe { D3DKMTEnumAdapters2(&mut list) }.is_err() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for adapter in &adapters[..list.NumAdapters as usize] {
        found.extend(read_gpu(adapter));
        unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: adapter.hAdapter }) }.ok().ok();
    }
    found
}

fn read_gpu(adapter: &D3DKMT_ADAPTERINFO) -> Option<Gpu> {
    const RENDER: u32 = 1 << 0;
    const SOFTWARE: u32 = 1 << 2;
    const INDIRECT_DISPLAY: u32 = 1 << 6;
    let kind: D3DKMT_ADAPTERTYPE = query(adapter.hAdapter, KMTQAITYPE_ADAPTERTYPE)?;
    // Программный рендер и виртуальные мониторы (Parsec, Virtual Desktop) видеокартами не считаются.
    if unsafe { kind.Anonymous.Value } & (RENDER | SOFTWARE | INDIRECT_DISPLAY) != RENDER {
        return None;
    }
    let info: D3DKMT_ADAPTERREGISTRYINFO = query(adapter.hAdapter, KMTQAITYPE_ADAPTERREGISTRYINFO)?;
    let text = info.AdapterString;
    let name = String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())]);
    let sensors: Option<D3DKMT_ADAPTER_PERFDATA> = query(adapter.hAdapter, KMTQAITYPE_ADAPTERPERFDATA);
    let LUID { HighPart, LowPart } = adapter.AdapterLuid;
    Some(Gpu {
        id: format!("gpu-{HighPart:x}-{LowPart:x}"),
        name,
        // Десятые доли градуса; ноль означает, что драйвер датчик не отдаёт.
        temperature: sensors.map(|s| f64::from(s.Temperature) / 10.0).filter(|t| (1.0..150.0).contains(t)),
        nodes: (0..node_count(adapter.AdapterLuid)).map(|node| running_time(adapter.AdapterLuid, node)).collect(),
    })
}

fn query<T: Default>(adapter: u32, kind: KMTQUERYADAPTERINFOTYPE) -> Option<T> {
    let mut data = T::default();
    let mut request = D3DKMT_QUERYADAPTERINFO {
        hAdapter: adapter,
        Type: kind,
        pPrivateDriverData: (&raw mut data).cast::<c_void>(),
        PrivateDriverDataSize: size_of::<T>() as u32,
    };
    unsafe { D3DKMTQueryAdapterInfo(&mut request) }.is_ok().then_some(data)
}

fn node_count(luid: LUID) -> u32 {
    let mut request = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_ADAPTER, AdapterLuid: luid, ..Default::default() };
    match unsafe { D3DKMTQueryStatistics(&raw mut request) }.is_ok() {
        true => unsafe { request.QueryResult.AdapterInformation.NodeCount },
        false => 0,
    }
}

fn running_time(luid: LUID, node: u32) -> i64 {
    let mut request = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_NODE, AdapterLuid: luid, ..Default::default() };
    request.Anonymous.QueryNode = D3DKMT_QUERYSTATISTICS_QUERY_NODE { NodeId: node };
    match unsafe { D3DKMTQueryStatistics(&raw mut request) }.is_ok() {
        true => unsafe { request.QueryResult.NodeInformation.GlobalInformation.RunningTime },
        false => 0,
    }
}

fn cpu_name() -> String {
    LOCAL_MACHINE
        .open(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .and_then(|key| key.get_string("ProcessorNameString"))
        .map(|name| name.trim().to_owned())
        .unwrap_or_else(|_| "Нет данных".into())
}

fn memory() -> Option<Memory> {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    let (total, available) = (status.ullTotalPhys, status.ullAvailPhys);
    let used = total.checked_sub(available).filter(|_| total > 0)?;
    Some(Memory { total, available, used, usage: 100.0 * used as f64 / total as f64 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_sample_is_consistent() {
        let monitor = Monitor::default();
        let sample = monitor.sample();
        println!("{}", serde_json::to_string_pretty(&*sample).unwrap());
        assert!((0.0..=100.0).contains(&sample.cpu.load.unwrap()));
        let memory = sample.memory.as_ref().unwrap();
        assert_eq!(memory.total, memory.available + memory.used);
        assert!(sample.uptime_seconds > 0);
        assert!(sample.gpus.iter().all(|gpu| gpu.load.is_some_and(|load| (0.0..=100.0).contains(&load))));
        assert!(Arc::ptr_eq(&sample, &monitor.sample()), "повторный запрос берётся из кэша");
    }
}
