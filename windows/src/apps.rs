//! Открытые приложения пользователя: список, обычный выход и принудительное завершение.
//! Телефон называет только случайный идентификатор снимка. Какие процессы за ним стоят, решает этот модуль,
//! и перед каждым действием проверяет, что это всё те же процессы.

use crate::{commands::Outcome, identity};
use parking_lot::Mutex;
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    ffi::c_void,
    mem::size_of,
    path::{Path, PathBuf},
    process::Command,
    ptr,
    sync::{Arc, LazyLock},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, FILETIME, HANDLE, HWND, LPARAM, WAIT_TIMEOUT, WPARAM},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush,
            SelectObject,
        },
        Security::{EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            Com::CoTaskMemFree,
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            Environment::ExpandEnvironmentStringsW,
            RemoteDesktop::ProcessIdToSessionId,
            SystemInformation::GetSystemWindowsDirectoryW,
            Threading::{
                GetCurrentProcess, GetCurrentProcessId, GetProcessTimes, IsProcessCritical, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
                WaitForSingleObject,
            },
        },
        UI::{
            Shell::{KF_FLAG_DEFAULT, NOTIFYICONIDENTIFIER, SHGetKnownFolderPath, Shell_NotifyIconGetRect},
            WindowsAndMessaging::{
                DI_IMAGE, DI_MASK, DI_NORMAL, DestroyIcon, DrawIconEx, EnumWindows, FindWindowExW, GW_OWNER, GetShellWindow, GetWindow,
                GetWindowTextLengthW, GetWindowThreadProcessId, HICON, HWND_MESSAGE, IsWindowVisible, PostMessageW, PrivateExtractIconsW, WM_CLOSE,
            },
        },
    },
    core::{BOOL, GUID, HSTRING, Owned, PCWSTR, PWSTR},
};
use windows_registry::CURRENT_USER;

/// Сколько живёт снимок: команда по более старому списку отклоняется.
const SNAPSHOT_LIFETIME: Duration = Duration::from_secs(120);
const ICON_SIZE: i32 = 48;

const BLOCKED: [&str; 13] = [
    "pcremote.exe",
    "explorer.exe",
    "dwm.exe",
    "winlogon.exe",
    "csrss.exe",
    "lsass.exe",
    "services.exe",
    "svchost.exe",
    "smss.exe",
    "sihost.exe",
    "taskhostw.exe",
    "fontdrvhost.exe",
    "systemsettings.exe",
];

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pub id: String,
    pub name: String,
    pub icon_png_base64: Option<String>,
    pub window_count: usize,
}

/// Процесс определяется номером вместе со временем запуска: сам номер Windows использует повторно.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Target {
    pid: u32,
    started: u64,
    path: String,
}

#[derive(Clone, PartialEq, Debug)]
struct Window {
    handle: isize,
    pid: u32,
    visible: bool,
}

struct Snapshot {
    processes: Vec<Target>,
    windows: Vec<Window>,
    seen: Instant,
}

#[derive(Clone)]
struct Face {
    name: String,
    icon: Option<String>,
}

#[derive(Default)]
pub struct Apps {
    snapshots: Mutex<HashMap<String, Arc<Snapshot>>>,
    /// Имена и иконки не меняются от опроса к опросу, поэтому читаются с диска один раз.
    faces: Mutex<HashMap<String, Face>>,
}

impl Apps {
    pub fn list(&self) -> Vec<App> {
        let processes: HashMap<u32, Target> = processes().into_iter().map(|p| (p.pid, p)).collect();
        let windows: Vec<Window> = windows().into_iter().filter(|w| processes.contains_key(&w.pid)).collect();
        let tray = Tray::read();

        // Приложение попадает в список, если у него есть видимое окно или живой значок в трее.
        let mut shown = Vec::<String>::new();
        for target in processes.values() {
            if shown.iter().any(|path| same_path(path, &target.path)) {
                continue;
            }
            let mut own = windows.iter().filter(|w| w.pid == target.pid);
            if (own.clone().any(|w| w.visible) || own.any(|w| tray.has_icon(&target.path, w.handle)) || tray.has_guid_icon(&target.path))
                && is_safe_executable(&target.path)
            {
                shown.push(target.path.clone());
            }
        }

        let mut snapshots = self.snapshots.lock();
        snapshots.retain(|_, snapshot| snapshot.seen.elapsed() < SNAPSHOT_LIFETIME);
        let mut apps: Vec<App> = shown
            .into_iter()
            .map(|path| {
                let related = related(&path, &processes);
                let windows: Vec<Window> = windows.iter().filter(|w| related.iter().any(|t| t.pid == w.pid)).cloned().collect();
                // Ничего не изменилось: идентификатор прежний, чтобы карточка на телефоне не дёргалась.
                let known = snapshots.iter().find(|(_, s)| s.processes == related && s.windows == windows).map(|(id, _)| id.clone());
                let id = known.unwrap_or_else(identity::random_hex);
                let Face { name, icon } = self.faces.lock().entry(path.to_lowercase()).or_insert_with(|| face(&path)).clone();
                let app = App { id: id.clone(), name, icon_png_base64: icon, window_count: windows.iter().filter(|w| w.visible).count() };
                snapshots.insert(id, Arc::new(Snapshot { processes: related, windows, seen: Instant::now() }));
                app
            })
            .collect();
        apps.sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
        apps
    }

    pub fn exit(&self, id: &str) -> Outcome {
        let Some(snapshot) = self.current(id) else { return stale() };
        let mut asked = 0;
        if let Some(steam) = snapshot.processes.iter().find(|t| is_steam(&t.path)) {
            // Steam сворачивается в трей вместо выхода, зато понимает собственную команду завершения.
            match Command::new(&steam.path).arg("-shutdown").spawn() {
                Ok(_) => asked = 1,
                Err(_) => return Outcome::failed("Не удалось отправить Steam запрос на выход."),
            }
        } else {
            for window in &snapshot.windows {
                let handle = HWND(window.handle as *mut c_void);
                let still_owned = owner(handle) == window.pid && snapshot.processes.iter().any(|t| t.pid == window.pid && is_current(t));
                if still_owned
                    && unsafe { GetWindowTextLengthW(handle) } > 0
                    && unsafe { PostMessageW(Some(handle), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok()
                {
                    asked += 1;
                }
            }
        }
        if asked == 0 {
            return Outcome::failed("Приложение не поддерживает обычный выход. Используйте «Завершить принудительно».");
        }
        wait_for_exit(&snapshot.processes, Duration::from_secs(5));
        let survivors =
            snapshot.processes.iter().any(is_running) || processes().iter().any(|p| snapshot.processes.iter().any(|t| same_path(&t.path, &p.path)));
        match survivors {
            true => Outcome::failed("Запрос на выход отправлен, но приложение продолжает работать. Используйте «Завершить принудительно»."),
            false => Outcome::done("Приложение завершило работу."),
        }
    }

    pub fn terminate(&self, id: &str) -> Outcome {
        match self.current(id) {
            Some(snapshot) => terminate(&snapshot.processes),
            None => stale(),
        }
    }

    pub fn terminate_all(&self) -> Outcome {
        let current = self.list();
        let targets: HashSet<Target> = {
            let snapshots = self.snapshots.lock();
            current.iter().filter_map(|app| snapshots.get(&app.id)).flat_map(|s| s.processes.clone()).collect()
        };
        terminate(&targets.into_iter().collect::<Vec<_>>())
    }

    fn current(&self, id: &str) -> Option<Arc<Snapshot>> {
        let snapshot = self.snapshots.lock().get(id).cloned()?;
        (snapshot.seen.elapsed() < SNAPSHOT_LIFETIME && !snapshot.processes.is_empty() && snapshot.processes.iter().all(is_current))
            .then_some(snapshot)
    }
}

fn stale() -> Outcome {
    Outcome::failed("Список приложений устарел. Обновите его.")
}

fn terminate(targets: &[Target]) -> Outcome {
    let mut errors = Vec::new();
    for target in targets {
        // Дескриптор открыт до проверки и удерживается до конца: под тем же номером не окажется другой процесс.
        match inspect(target.pid) {
            Some((process, found)) if found == *target && is_safe_executable(&target.path) => {
                if let Err(error) = unsafe { TerminateProcess(*process, u32::MAX) } {
                    errors.push(format!("PID {}: {}", target.pid, error.message()));
                }
            }
            _ if is_running(target) => errors.push(format!("PID {}: цель изменилась или недоступна", target.pid)),
            _ => {}
        }
    }
    wait_for_exit(targets, Duration::from_secs(3));
    // Некоторые приложения тут же поднимаются снова; за секунду это становится видно.
    thread::sleep(Duration::from_secs(1));
    let restarted = processes().iter().any(|p| targets.iter().any(|t| same_path(&t.path, &p.path)) && !targets.contains(p));
    let (success, message) = if restarted {
        (false, "Обнаружен новый экземпляр приложения. Обновите список.".into())
    } else if targets.iter().any(is_running) {
        (false, "Часть процессов продолжает работать.".into())
    } else if errors.is_empty() {
        (true, "Все проверенные процессы завершены.".into())
    } else {
        (false, format!("Завершение неполное, ошибок: {}", errors.len()))
    };
    Outcome { success, message, errors }
}

fn wait_for_exit(targets: &[Target], limit: Duration) {
    let started = Instant::now();
    while started.elapsed() < limit && targets.iter().any(is_running) {
        thread::sleep(Duration::from_millis(100));
    }
}

/// Открывает процесс, если это обычное приложение того же пользователя в том же сеансе.
/// Право на завершение запрашивается сразу: чего нельзя закрыть, того нет и в списке.
fn inspect(pid: u32) -> Option<(Owned<HANDLE>, Target)> {
    unsafe {
        if pid == 0 || pid == GetCurrentProcessId() || pid == owner(GetShellWindow()) || session(pid)? != session(GetCurrentProcessId())? {
            return None;
        }
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
        let process = Owned::new(OpenProcess(access, false, pid).ok()?);
        let mut critical = BOOL(1);
        IsProcessCritical(*process, &mut critical).ok()?;
        if critical.as_bool() || WaitForSingleObject(*process, 0) != WAIT_TIMEOUT || !belongs_to_user(*process)? {
            return None;
        }
        let (path, started) = (path_of(*process)?, start_time(*process)?);
        Some((process, Target { pid, started, path }))
    }
}

/// Файл любого процесса, в том числе чужого; `None`, если Windows его не называет.
pub fn image_path(pid: u32) -> Option<String> {
    let process = unsafe { Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?) };
    path_of(*process)
}

fn path_of(process: HANDLE) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length) }.ok()?;
    String::from_utf16(&buffer[..length as usize]).ok()
}

fn start_time(process: HANDLE) -> Option<u64> {
    let (mut created, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    Some(crate::clock::ticks(created))
}

fn session(pid: u32) -> Option<u32> {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(pid, &mut session) }.ok()?;
    Some(session)
}

fn belongs_to_user(process: HANDLE) -> Option<bool> {
    static OWN: LazyLock<Option<Vec<u64>>> = LazyLock::new(|| token_user(unsafe { GetCurrentProcess() }));
    let (theirs, ours) = (token_user(process)?, OWN.as_ref()?);
    let sid = |buffer: &Vec<u64>| unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    Some(unsafe { EqualSid(sid(&theirs), sid(ours)) }.is_ok())
}

/// `TOKEN_USER` вместе с SID, на который он ссылается; `u64` даёт нужное выравнивание.
fn token_user(process: HANDLE) -> Option<Vec<u64>> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let token = Owned::new(token);
        let mut buffer = vec![0u64; 16];
        let mut length = 0;
        GetTokenInformation(*token, TokenUser, Some(buffer.as_mut_ptr().cast()), size_of_val(&buffer[..]) as u32, &mut length).ok()?;
        Some(buffer)
    }
}

fn is_running(target: &Target) -> bool {
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, target.pid) {
            Ok(process) => {
                let process = Owned::new(process);
                start_time(*process) == Some(target.started) && WaitForSingleObject(*process, 0) == WAIT_TIMEOUT
            }
            // «Нет доступа» ещё не значит, что процесс завершился: в этом уверяет только неизвестный номер.
            Err(error) => error.code() != ERROR_INVALID_PARAMETER.to_hresult(),
        }
    }
}

fn is_current(target: &Target) -> bool {
    inspect(target.pid).is_some_and(|(_, found)| found == *target) && is_safe_executable(&target.path)
}

fn is_safe_executable(path: &str) -> bool {
    static WINDOWS: LazyLock<String> = LazyLock::new(|| {
        let mut buffer = [0u16; 260];
        let length = unsafe { GetSystemWindowsDirectoryW(Some(&mut buffer)) } as usize;
        format!("{}\\", String::from_utf16_lossy(&buffer[..length]).trim_end_matches('\\')).to_lowercase()
    });
    static OWN_NAME: LazyLock<String> = LazyLock::new(|| std::env::current_exe().map(|p| file_name(&p.to_string_lossy())).unwrap_or_default());
    let name = file_name(path);
    !BLOCKED.contains(&name.as_str()) && name != *OWN_NAME && !path.to_lowercase().starts_with(WINDOWS.as_str()) && Path::new(path).is_file()
}

fn file_name(path: &str) -> String {
    path.rsplit('\\').next().unwrap_or(path).to_lowercase()
}

fn same_path(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

fn processes() -> Vec<Target> {
    process_ids().into_iter().filter_map(|(pid, _)| inspect(pid)).map(|(_, target)| target).collect()
}

/// Пары «процесс, родитель».
fn process_ids() -> Vec<(u32, u32)> {
    let mut ids = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return ids };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more.is_ok() {
            ids.push((entry.th32ProcessID, entry.th32ParentProcessID));
            more = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    ids
}

/// Процессы того же файла, а для Steam ещё и его веб-помощники с проверенной цепочкой родителей. Игры не входят.
fn related(path: &str, processes: &HashMap<u32, Target>) -> Vec<Target> {
    let mut targets: Vec<Target> = processes.values().filter(|p| same_path(&p.path, path)).cloned().collect();
    if is_steam(path) {
        let helpers = Path::new(path).with_file_name("bin").join("cef").to_string_lossy().to_lowercase() + "\\";
        let parents: HashMap<u32, u32> = process_ids().into_iter().collect();
        let is_helper = |p: &Target| file_name(&p.path) == "steamwebhelper.exe" && p.path.to_lowercase().starts_with(&helpers);
        let mut candidates: Vec<&Target> = processes.values().filter(|p| is_helper(p)).collect();
        loop {
            let (children, rest): (Vec<_>, Vec<_>) =
                candidates.into_iter().partition(|p| targets.iter().any(|t| parents.get(&p.pid) == Some(&t.pid) && t.started <= p.started));
            if children.is_empty() {
                break;
            }
            targets.extend(children.into_iter().cloned());
            candidates = rest;
        }
    }
    targets.sort_by_key(|t| t.pid);
    targets
}

fn is_steam(path: &str) -> bool {
    file_name(path) == "steam.exe"
        && CURRENT_USER
            .open(r"Software\Valve\Steam")
            .and_then(|key| key.get_string("SteamExe"))
            .is_ok_and(|installed| same_path(&installed.replace('/', "\\"), path))
        && version_string(path, "CompanyName").as_deref() == Some("Valve Corporation")
}

fn windows() -> Vec<Window> {
    unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(window) };
        true.into()
    }
    let mut top_level = Vec::<HWND>::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut top_level as isize)) };
    let mut found: Vec<Window> = top_level
        .into_iter()
        .map(|window| unsafe {
            let visible = IsWindowVisible(window).as_bool() && GetWindow(window, GW_OWNER).is_err() && GetWindowTextLengthW(window) > 0;
            Window { handle: window.0 as isize, pid: owner(window), visible }
        })
        .collect();
    // Окна только для сообщений тоже держат значки в трее, но EnumWindows их не показывает.
    let mut previous = None;
    while let Ok(window) = unsafe { FindWindowExW(Some(HWND_MESSAGE), previous, None, None) } {
        found.push(Window { handle: window.0 as isize, pid: owner(window), visible: false });
        previous = Some(window);
    }
    found.sort_by_key(|w| w.handle);
    found
}

fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

/// Значки области уведомлений. Записи реестра говорят лишь, что искать: жив ли значок, отвечает оболочка.
struct Tray {
    /// Windows 11: номера значков каждого приложения. `None`, если Windows их не хранит.
    icons: Option<Vec<(String, u32)>>,
    /// Приложения, чей значок опознаётся по GUID и сейчас показан.
    guid_paths: Vec<String>,
}

impl Tray {
    fn read() -> Self {
        let Ok(settings) = CURRENT_USER.open(r"Control Panel\NotifyIconSettings") else {
            return Self { icons: None, guid_paths: Vec::new() };
        };
        let (mut icons, mut guid_paths) = (Vec::new(), Vec::new());
        for name in settings.keys().into_iter().flatten() {
            let Ok(entry) = settings.open(&name) else { continue };
            let Some(path) = entry.get_string("ExecutablePath").ok().and_then(|path| expand(&path)) else { continue };
            if let Ok(id) = entry.get_u32("UID") {
                icons.push((path, id));
            } else if let Some(guid) = entry.get_string("IconGuid").ok().and_then(|guid| parse_guid(&guid))
                && is_icon_alive(NOTIFYICONIDENTIFIER { guidItem: guid, ..Default::default() })
            {
                guid_paths.push(path);
            }
        }
        Self { icons: Some(icons), guid_paths }
    }

    fn has_icon(&self, path: &str, window: isize) -> bool {
        let alive = |id| is_icon_alive(NOTIFYICONIDENTIFIER { hWnd: HWND(window as *mut c_void), uID: id, ..Default::default() });
        match &self.icons {
            Some(icons) => icons.iter().any(|(owner, id)| same_path(owner, path) && alive(*id)),
            // Windows 10: номера неизвестны, обычно это небольшие числа.
            None => (0..17).any(alive),
        }
    }

    fn has_guid_icon(&self, path: &str) -> bool {
        self.guid_paths.iter().any(|known| same_path(known, path))
    }
}

fn is_icon_alive(mut icon: NOTIFYICONIDENTIFIER) -> bool {
    icon.cbSize = size_of::<NOTIFYICONIDENTIFIER>() as u32;
    unsafe { Shell_NotifyIconGetRect(&icon) }.is_ok()
}

/// Путь в реестре может начинаться с GUID известной папки: `{6D80…}\Docker\Docker Desktop.exe`.
fn expand(path: &str) -> Option<String> {
    if let Some((folder, rest)) = path.split_once('}') {
        let folder = parse_guid(&format!("{folder}}}"))?;
        return unsafe {
            let pointer = SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None).ok()?;
            let base = pointer.to_string();
            CoTaskMemFree(Some(pointer.0.cast()));
            Some(base.ok()? + rest)
        };
    }
    let mut buffer = vec![0u16; 1024];
    let length = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(path), Some(&mut buffer)) } as usize;
    String::from_utf16(buffer.get(..length.checked_sub(1)?)?).ok()
}

fn parse_guid(text: &str) -> Option<GUID> {
    let digits = text.strip_prefix('{')?.strip_suffix('}')?.replace('-', "");
    (digits.len() == 32).then(|| u128::from_str_radix(&digits, 16).ok().map(GUID::from_u128)).flatten()
}

fn face(path: &str) -> Face {
    let stem = || PathBuf::from(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    Face { name: version_string(path, "FileDescription").unwrap_or_else(stem), icon: icon_png(path).map(|png| identity::base64(&png)) }
}

/// Строка из сведений о версии файла: на языке самого файла, иначе на английском.
pub fn version_string(path: &str, field: &str) -> Option<String> {
    let path = HSTRING::from(path);
    unsafe {
        let mut data = vec![0u8; GetFileVersionInfoSizeW(&path, None) as usize];
        GetFileVersionInfoW(&path, None, data.len() as u32, data.as_mut_ptr().cast()).ok()?;
        let value = |block: &str| {
            let (mut pointer, mut length) = (ptr::null_mut(), 0);
            let found = VerQueryValueW(data.as_ptr().cast(), &HSTRING::from(block), &mut pointer, &mut length);
            (found.as_bool() && length > 0).then_some((pointer.cast::<u16>(), length as usize))
        };
        let language = value(r"\VarFileInfo\Translation").map(|(pair, _)| format!("{:04x}{:04x}", *pair, *pair.add(1)));
        language.into_iter().chain(["040904b0", "040904e4", "04090000"].map(String::from)).find_map(|language| {
            let (text, _) = value(&format!(r"\StringFileInfo\{language}\{field}"))?;
            let text = PCWSTR(text).to_string().ok()?.trim().to_owned();
            (!text.is_empty()).then_some(text)
        })
    }
}

fn icon_png(path: &str) -> Option<Vec<u8>> {
    let mut wide = [0u16; 260];
    let encoded: Vec<u16> = path.encode_utf16().collect();
    wide.get_mut(..encoded.len())?.copy_from_slice(&encoded);
    if encoded.len() == wide.len() {
        return None;
    }
    let mut icon = [HICON::default()];
    let pixels = unsafe {
        if PrivateExtractIconsW(&wide, 0, ICON_SIZE, ICON_SIZE, Some(&mut icon), None, 0) != 1 {
            return None;
        }
        let pixels = icon_pixels(icon[0]);
        let _ = DestroyIcon(icon[0]);
        pixels?
    };
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, ICON_SIZE as u32, ICON_SIZE as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header().ok()?.write_image_data(&pixels).ok()?;
    Some(out)
}

/// RGBA без предумножения.
unsafe fn icon_pixels(icon: HICON) -> Option<Vec<u8>> {
    let mut pixels = unsafe { draw_icon(icon, DI_NORMAL) }?;
    if pixels.iter().all(|[.., alpha]| *alpha == 0) {
        // Старая иконка без альфа-канала: прозрачность задаёт маска, где чёрный означает «рисовать».
        pixels = unsafe { draw_icon(icon, DI_IMAGE) }?;
        for (pixel, mask) in pixels.iter_mut().zip(unsafe { draw_icon(icon, DI_MASK) }?) {
            pixel[3] = if mask[0] == 0 { 255 } else { 0 };
        }
    }
    Some(
        pixels
            .into_iter()
            .flat_map(|[b, g, r, a]| {
                let restore = |c: u8| (u32::from(c) * 255 / u32::from(a).max(1)).min(255) as u8;
                [restore(r), restore(g), restore(b), a]
            })
            .collect(),
    )
}

unsafe fn draw_icon(icon: HICON, flags: windows::Win32::UI::WindowsAndMessaging::DI_FLAGS) -> Option<Vec<[u8; 4]>> {
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: ICON_SIZE,
                biHeight: -ICON_SIZE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let canvas = CreateCompatibleDC(None);
        let mut bits = ptr::null_mut();
        let bitmap = CreateDIBSection(Some(canvas), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let previous = SelectObject(canvas, bitmap.into());
        let drawn = DrawIconEx(canvas, 0, 0, icon, ICON_SIZE, ICON_SIZE, 0, None, flags);
        let _ = GdiFlush();
        let pixels = drawn.is_ok().then(|| std::slice::from_raw_parts(bits.cast::<[u8; 4]>(), (ICON_SIZE * ICON_SIZE) as usize).to_vec());
        SelectObject(canvas, previous);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(canvas);
        pixels
    }
}

/// Действия проверяются только на процессах, которые тест запустил сам.
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        env, fs,
        os::windows::process::CommandExt,
        process::{Child, Stdio},
    };
    use windows::Win32::{
        Foundation::LRESULT,
        System::Threading::CREATE_NO_WINDOW,
        UI::{
            Shell::{NIF_ICON, NIF_MESSAGE, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, IDI_APPLICATION, LoadIconW, MSG, PostQuitMessage, RegisterClassW,
                SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow, WM_APP, WM_DESTROY, WNDCLASSW, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW,
            },
        },
    };
    use windows::core::w;

    /// Подопытное приложение: копию этого файла запускают другие тесты.
    #[test]
    #[ignore = "запускается из других тестов"]
    fn sample() {
        unsafe extern "system" fn handle(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
            match message {
                WM_CLOSE if env::var("SAMPLE").is_ok_and(|mode| mode.contains("stubborn")) => {
                    let _ = unsafe { ShowWindow(window, SW_HIDE) };
                    LRESULT(0)
                }
                WM_DESTROY => {
                    unsafe { PostQuitMessage(0) };
                    LRESULT(0)
                }
                _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
            }
        }
        let mode = env::var("SAMPLE").unwrap_or_default();
        unsafe {
            let class = WNDCLASSW { lpfnWndProc: Some(handle), lpszClassName: w!("PCRemoteSample"), ..Default::default() };
            RegisterClassW(&class);
            let title = w!("PC Remote: проверка");
            let window =
                CreateWindowExW(WS_EX_NOACTIVATE, class.lpszClassName, title, WS_OVERLAPPEDWINDOW, -9000, -9000, 200, 100, None, None, None, None)
                    .unwrap();
            if !mode.contains("hidden") {
                let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            }
            let mut icon = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 7, ..Default::default() };
            if mode.contains("tray") {
                (icon.uFlags, icon.uCallbackMessage) = (NIF_ICON | NIF_MESSAGE, WM_APP);
                icon.hIcon = LoadIconW(None, IDI_APPLICATION).unwrap();
                assert!(Shell_NotifyIconW(NIM_ADD, &icon).as_bool());
            }
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                DispatchMessageW(&message);
            }
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon);
        }
    }

    struct Bench {
        apps: Apps,
        program: PathBuf,
        children: Vec<Child>,
    }

    impl Bench {
        fn new() -> Self {
            let folder = env::temp_dir().join("PCRemoteTests").join(identity::random_hex());
            fs::create_dir_all(&folder).unwrap();
            let program = folder.join(format!("PCRemoteSample-{}.exe", &identity::random_hex()[..8]));
            fs::copy(env::current_exe().unwrap(), &program).unwrap();
            Self { apps: Apps::default(), program, children: Vec::new() }
        }

        fn start(&mut self, mode: &str) {
            let mut command = Command::new(&self.program);
            command.args(["apps::tests::sample", "--exact", "--ignored"]).env("SAMPLE", mode).stdout(Stdio::null()).stderr(Stdio::null());
            self.children.push(command.creation_flags(CREATE_NO_WINDOW.0).spawn().unwrap());
        }

        fn find(&self) -> Option<App> {
            let (list, program) = (self.apps.list(), self.program.to_string_lossy());
            let snapshots = self.apps.snapshots.lock();
            list.into_iter().find(|app| same_path(&snapshots[&app.id].processes[0].path, &program))
        }

        fn wait(&self, ready: impl Fn(&App) -> bool) -> App {
            let started = Instant::now();
            loop {
                if let Some(app) = self.find().filter(|app| ready(app)) {
                    return app;
                }
                assert!(started.elapsed() < Duration::from_secs(15), "подопытное окно не появилось в списке");
                thread::sleep(Duration::from_millis(100));
            }
        }

        fn all_exited(&mut self) -> bool {
            self.children.iter_mut().all(|child| child.try_wait().unwrap().is_some())
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            for child in &mut self.children {
                let _ = child.kill();
                let _ = child.wait();
            }
            // Windows 11 запоминает каждый значок в трее: убираем запись о подопытном.
            if let Ok(settings) = CURRENT_USER.options().read().write().open(r"Control Panel\NotifyIconSettings") {
                let program = self.program.to_string_lossy().into_owned();
                for name in settings.keys().into_iter().flatten().collect::<Vec<_>>() {
                    if settings.open(&name).and_then(|key| key.get_string("ExecutablePath")).is_ok_and(|path| same_path(&path, &program)) {
                        let _ = settings.remove_tree(&name);
                    }
                }
            }
            let _ = fs::remove_dir_all(self.program.parent().unwrap());
        }
    }

    #[test]
    fn windows_are_grouped_and_terminated_together() {
        let mut bench = Bench::new();
        bench.start("");
        bench.start("");
        let app = bench.wait(|app| app.window_count == 2);
        assert_eq!(bench.find().unwrap().id, app.id, "без изменений идентификатор прежний");
        let outcome = bench.apps.terminate(&app.id);
        assert!(outcome.success, "{}", outcome.message);
        assert!(bench.all_exited());
        assert!(!bench.apps.terminate(&app.id).success, "устаревший идентификатор отклонён");
    }

    #[test]
    fn normal_exit_closes_the_window() {
        let mut bench = Bench::new();
        bench.start("");
        let app = bench.wait(|app| app.window_count == 1);
        let outcome = bench.apps.exit(&app.id);
        assert!(outcome.success, "{}", outcome.message);
        assert!(bench.all_exited());
    }

    #[test]
    fn closing_to_tray_is_not_an_exit() {
        let mut bench = Bench::new();
        bench.start("tray stubborn");
        let app = bench.wait(|app| app.window_count == 1);
        assert!(!bench.apps.exit(&app.id).success);
        let app = bench.wait(|app| app.window_count == 0);
        assert!(bench.apps.terminate(&app.id).success);
        assert!(bench.all_exited());
    }

    #[test]
    fn hidden_window_without_tray_icon_is_not_listed() {
        let mut bench = Bench::new();
        bench.start("hidden");
        thread::sleep(Duration::from_secs(2));
        assert!(bench.find().is_none());
    }

    #[test]
    fn system_and_own_programs_are_protected() {
        for path in [r"C:\Windows\explorer.exe", r"C:\Windows\System32\notepad.exe", r"D:\Tools\PCRemote.exe", r"C:\нет такого файла.exe"]
        {
            assert!(!is_safe_executable(path), "{path}");
        }
        assert!(!is_safe_executable(&env::current_exe().unwrap().to_string_lossy()));
        let started = Instant::now();
        let apps = Apps::default();
        let list = apps.list();
        println!("первый опрос {:?}, приложений {}", started.elapsed(), list.len());
        let started = Instant::now();
        apps.list();
        println!("повторный опрос {:?}", started.elapsed());
        assert!(list.iter().all(|app| app.name != "Проводник"));
    }
}
