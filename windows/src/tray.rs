//! Значок в трее, единственный экземпляр приложения и системные сообщения.

use crate::Core;
use std::{
    mem::size_of,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW, FindWindowW,
                GetMessageW, GetSystemMetrics, GetWindowThreadProcessId, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, MB_ICONWARNING, MB_OK,
                MF_STRING, MSG, MessageBoxW, PostMessageW, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SYSTEM_METRICS_INDEX,
                SetForegroundWindow, SetMenuDefaultItem, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage,
                WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU, WM_ENDSESSION, WM_NULL, WNDCLASSW, WS_OVERLAPPED,
            },
        },
    },
    core::{HSTRING, Owned, PCWSTR, w},
};

const CLASS: PCWSTR = w!("PCRemote.Tray");
const ICON_EVENT: u32 = WM_APP + 1;
const OPEN_REQUEST: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;

static OPEN: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);
static CORE: OnceLock<Arc<Core>> = OnceLock::new();

pub enum Request {
    Open,
    Quit,
}

/// Забирает просьбу показать окно: щелчок по значку или повторный запуск программы.
pub fn take_open() -> bool {
    OPEN.swap(false, Ordering::Relaxed)
}

/// Завершает программу так же, как «Выход» в меню значка.
pub fn quit() {
    request(&QUIT);
}

pub fn is_quitting() -> bool {
    QUIT.load(Ordering::Relaxed)
}

pub fn alert(message: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(message), w!("PC Remote"), MB_OK | MB_ICONWARNING) };
}

/// `None`, если программа уже запущена: тогда открывается её окно. Имя мьютекса общее с версиями 1.0.x.
pub fn claim_instance() -> Option<Owned<HANDLE>> {
    unsafe {
        let mutex = CreateMutexW(None, true, w!("Local\\PCRemote-8C4E3A26"));
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return mutex.ok().map(|handle| Owned::new(handle));
        }
        match FindWindowW(CLASS, None) {
            Ok(window) => {
                let mut process = 0;
                GetWindowThreadProcessId(window, Some(&mut process));
                let _ = AllowSetForegroundWindow(process);
                let _ = PostMessageW(Some(window), OPEN_REQUEST, WPARAM(0), LPARAM(0));
            }
            Err(_) => alert("Уже запущена прежняя версия PC Remote. Закройте её через значок в трее и попробуйте снова."),
        }
        None
    }
}

/// Иконка программы нужного размера из ресурсов exe.
pub fn app_icon(size: SYSTEM_METRICS_INDEX) -> HICON {
    unsafe {
        let pixels = GetSystemMetrics(size);
        LoadImageW(Some(instance()), PCWSTR(1 as _), IMAGE_ICON, pixels, pixels, LR_DEFAULTCOLOR).map(|icon| HICON(icon.0)).unwrap_or_default()
    }
}

fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None) }.map(Into::into).unwrap_or_default()
}

pub struct Tray {
    window: HWND,
}

impl Tray {
    pub fn new(core: Arc<Core>) -> Self {
        let _ = CORE.set(core);
        let window = unsafe {
            let class = WNDCLASSW { lpfnWndProc: Some(handle_message), hInstance: instance(), lpszClassName: CLASS, ..Default::default() };
            RegisterClassW(&class);
            // Обычное скрытое окно, а не message-only: те не получают TaskbarCreated и WM_ENDSESSION.
            CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("PC Remote"), WS_OVERLAPPED, 0, 0, 0, 0, None, None, Some(instance()), None)
        };
        let window = window.unwrap_or_default();
        show_icon(window);
        Self { window }
    }

    /// Обрабатывает сообщения, пока окна нет. Открытое окно обрабатывает их в собственном цикле.
    pub fn wait(&self) -> Request {
        let mut message = MSG::default();
        loop {
            if is_quitting() {
                return Request::Quit;
            }
            if take_open() {
                return Request::Open;
            }
            unsafe {
                if GetMessageW(&mut message, None, 0, 0).0 <= 0 {
                    return Request::Quit;
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(self.window)) };
    }
}

fn icon_data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: ICON_ID, ..Default::default() }
}

fn show_icon(window: HWND) {
    let mut data = icon_data(window);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = ICON_EVENT;
    data.hIcon = app_icon(SM_CXSMICON);
    for (to, from) in data.szTip.iter_mut().zip("PC Remote".encode_utf16()) {
        *to = from;
    }
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &data);
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

fn request(flag: &AtomicBool) {
    flag.store(true, Ordering::Relaxed);
    if let Some(core) = CORE.get() {
        core.notify();
    }
}

unsafe extern "system" fn handle_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
    let taskbar_created = *TASKBAR_CREATED.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    match message {
        OPEN_REQUEST => request(&OPEN),
        ICON_EVENT => match lparam.0 as u32 & 0xFFFF {
            NIN_SELECT => request(&OPEN),
            WM_CONTEXTMENU => {
                let at = POINT { x: i32::from(wparam.0 as i16), y: i32::from((wparam.0 >> 16) as i16) };
                unsafe { show_menu(window, at) }
            }
            _ => {}
        },
        WM_ENDSESSION if wparam.0 != 0 => {
            if let Some(core) = CORE.get() {
                let _ = core.store.flush();
            }
        }
        // Проводник перезапустился, и прежние значки пропали.
        _ if message == taskbar_created => show_icon(window),
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

unsafe fn show_menu(window: HWND, at: POINT) {
    const OPEN_ITEM: usize = 1;
    const QUIT_ITEM: usize = 2;
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, OPEN_ITEM, w!("Открыть"));
        let _ = AppendMenuW(menu, MF_STRING, QUIT_ITEM, w!("Выход"));
        let _ = SetMenuDefaultItem(menu, OPEN_ITEM as u32, 0);
        // Без этого меню не закроется щелчком мимо него.
        let _ = SetForegroundWindow(window);
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, at.x, at.y, None, window, None);
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match choice.0 as usize {
            OPEN_ITEM => request(&OPEN),
            QUIT_ITEM => quit(),
            _ => {}
        }
    }
}
