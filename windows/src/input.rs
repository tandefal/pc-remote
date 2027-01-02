//! Мышь и клавиатура с телефона. Клавиши телефон называет только из списка ниже, текст набирает любой.
//! Окна программ, запущенных от имени администратора, Windows от такого ввода защищает.

use serde::Deserialize;
use windows::Win32::{
    Foundation::RECT,
    UI::{
        Input::KeyboardAndMouse::{
            INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
            MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
            MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_BACK,
            VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN,
            VK_RIGHT, VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_TAB, VK_UP,
        },
        WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Button {
    Left,
    Right,
}

/// Кнопки мыши, которые сейчас держит телефон. Если связь оборвалась, они отпускаются сами.
#[derive(Default)]
pub struct Mouse {
    held: Vec<Button>,
}

impl Mouse {
    /// Ставит курсор в точку монитора: доли его ширины и высоты от нуля до единицы.
    pub fn move_to(&self, monitor: RECT, x: f64, y: f64) {
        #[cfg(test)]
        tests::note(monitor, x, y);
        let screen = unsafe {
            let (left, top) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            RECT { left, top, right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN) }
        };
        let (dx, dy) = position(monitor, screen, x, y);
        send(&[mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, dx, dy)]);
    }

    pub fn press(&mut self, button: Button, down: bool) {
        self.held.retain(|held| *held != button);
        if down {
            self.held.push(button);
        }
        send(&[click(button, down)]);
    }

    pub fn double_click(&self) {
        send(&[true, false, true, false].map(|down| click(Button::Left, down)));
    }
}

impl Drop for Mouse {
    fn drop(&mut self) {
        for button in &self.held {
            send(&[click(*button, false)]);
        }
    }
}

/// Сочетание клавиш: нажимает по порядку, отпускает в обратном. Незнакомая клавиша отменяет всё сочетание.
pub fn keys(names: &[String]) {
    let Some(keys) = names.iter().map(|name| key(name)).collect::<Option<Vec<_>>>() else { return };
    let down = keys.iter().map(|&key| keyboard(key, KEYBD_EVENT_FLAGS(0)));
    let up = keys.iter().rev().map(|&key| keyboard(key, KEYEVENTF_KEYUP));
    send(&down.chain(up).collect::<Vec<_>>());
}

/// Стирает столько знаков перед курсором и набирает текст. Программам приходят сами буквы, а не нажатия клавиш, поэтому
/// раскладка на компьютере не важна.
pub fn text(erase: u16, text: &str) {
    let tap = |key| [KEYBD_EVENT_FLAGS(0), KEYEVENTF_KEYUP].map(|flags| keyboard(key, flags));
    let letter = |unit| {
        [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP].map(|flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wScan: unit, dwFlags: flags, ..Default::default() } },
        })
    };
    const ENTER: u16 = b'\n' as u16;
    let erased = (0..erase).flat_map(|_| tap(VK_BACK));
    let typed = text.encode_utf16().filter(|&unit| unit == ENTER || unit >= 32);
    send(&erased.chain(typed.flat_map(|unit| if unit == ENTER { tap(VK_RETURN) } else { letter(unit) })).collect::<Vec<_>>());
}

fn key(name: &str) -> Option<VIRTUAL_KEY> {
    Some(match name {
        "ctrl" => VK_CONTROL,
        "alt" => VK_MENU,
        "shift" => VK_SHIFT,
        "win" => VK_LWIN,
        "enter" => VK_RETURN,
        "esc" => VK_ESCAPE,
        "tab" => VK_TAB,
        "space" => VK_SPACE,
        "backspace" => VK_BACK,
        "delete" => VK_DELETE,
        "insert" => VK_INSERT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" => VK_PRIOR,
        "pagedown" => VK_NEXT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "printscreen" => VK_SNAPSHOT,
        _ => match name.as_bytes() {
            // Коды букв и цифр совпадают с ASCII, поэтому сочетания не зависят от раскладки.
            [c @ (b'a'..=b'z' | b'0'..=b'9')] => VIRTUAL_KEY(c.to_ascii_uppercase().into()),
            [b'f', number @ ..] => {
                let number: u16 = str::from_utf8(number).ok()?.parse().ok().filter(|n| (1..=12).contains(n))?;
                VIRTUAL_KEY(VK_F1.0 + number - 1)
            }
            _ => return None,
        },
    })
}

fn keyboard(key: VIRTUAL_KEY, mut flags: KEYBD_EVENT_FLAGS) -> INPUT {
    // Без этого признака стрелки и соседние с ними клавиши считаются клавишами цифрового блока.
    const EXTENDED: [VIRTUAL_KEY; 12] =
        [VK_LWIN, VK_DELETE, VK_INSERT, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_SNAPSHOT];
    if EXTENDED.contains(&key) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let scan = unsafe { MapVirtualKeyW(key.0.into(), MAPVK_VK_TO_VSC) } as u16;
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, wScan: scan, dwFlags: flags, ..Default::default() } } }
}

fn click(button: Button, down: bool) -> INPUT {
    // Левша меняет кнопки местами в настройках Windows: «левая» на телефоне остаётся основной.
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let flags = match ((button == Button::Left) != swapped, down) {
        (true, true) => MOUSEEVENTF_LEFTDOWN,
        (true, false) => MOUSEEVENTF_LEFTUP,
        (false, true) => MOUSEEVENTF_RIGHTDOWN,
        (false, false) => MOUSEEVENTF_RIGHTUP,
    };
    mouse(flags, 0, 0)
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, dwFlags: flags, ..Default::default() } } }
}

/// Windows делит весь рабочий стол на 65536 частей и округляет вниз, поэтому здесь округляем вверх: курсор попадёт
/// ровно в нужный пиксель.
fn position(monitor: RECT, screen: RECT, x: f64, y: f64) -> (i32, i32) {
    let axis = |from: i32, to: i32, start: i32, end: i32, part: f64| {
        let part = if part.is_finite() { part.clamp(0.0, 1.0) } else { 0.5 };
        let pixel = (f64::from(to - from) * part).min(f64::from(to - from - 1)) as i64 + i64::from(from - start);
        ((pixel * 65536 + i64::from(end - start) - 1) / i64::from((end - start).max(1))) as i32
    };
    (axis(monitor.left, monitor.right, screen.left, screen.right, x), axis(monitor.top, monitor.bottom, screen.top, screen.bottom, y))
}

fn send(events: &[INPUT]) {
    #[cfg(test)]
    if tests::intercept(events) {
        return;
    }
    unsafe { SendInput(events, size_of::<INPUT>() as i32) };
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use parking_lot::Mutex;
    use std::{
        cell::RefCell,
        sync::atomic::{AtomicBool, Ordering},
    };

    /// Настоящие мышь и клавиатура в тестах не трогаются, пока тест не попросит об этом прямо.
    static LIVE: AtomicBool = AtomicBool::new(false);
    thread_local! {
        /// Что ушло бы в Windows: нажатая (`+`) или отпущенная (`-`) кнопка или код клавиши. У каждого теста — своё.
        static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
    static CURSOR: Mutex<Option<(i32, i32)>> = Mutex::new(None);

    pub fn cursor() -> Option<(i32, i32)> {
        *CURSOR.lock()
    }

    pub fn note(monitor: RECT, x: f64, y: f64) {
        let pixel = |from: i32, to: i32, part: f64| from + (f64::from(to - from) * part) as i32;
        *CURSOR.lock() = Some((pixel(monitor.left, monitor.right, x), pixel(monitor.top, monitor.bottom, y)));
    }

    pub fn intercept(events: &[INPUT]) -> bool {
        let sign = |up: bool| if up { '-' } else { '+' };
        for event in events {
            let note = unsafe {
                match event.r#type {
                    INPUT_KEYBOARD => {
                        let KEYBDINPUT { wVk, wScan, dwFlags, .. } = event.Anonymous.ki;
                        // Буквы — как есть, половинки знаков вроде эмодзи и клавиши — кодом.
                        let letter = dwFlags.contains(KEYEVENTF_UNICODE).then(|| char::from_u32(wScan.into())).flatten();
                        let code = || format!("{:02X}", wVk.0 | if wVk.0 == 0 { wScan } else { 0 });
                        format!("{}{}", sign(dwFlags.contains(KEYEVENTF_KEYUP)), letter.map_or_else(code, String::from))
                    }
                    _ => match event.Anonymous.mi.dwFlags {
                        flags if flags.contains(MOUSEEVENTF_MOVE) => "move".into(),
                        flags => {
                            format!("{}{}", sign(flags == MOUSEEVENTF_LEFTUP || flags == MOUSEEVENTF_RIGHTUP), if flags.0 < 8 { "L" } else { "R" })
                        }
                    },
                }
            };
            LOG.with_borrow_mut(|log| log.push(note));
        }
        !LIVE.load(Ordering::Relaxed)
    }

    /// Забирает накопленное.
    pub fn sent() -> Vec<String> {
        LOG.take()
    }

    #[test]
    fn buttons_and_shortcuts_are_released() {
        {
            let mut mouse = Mouse::default();
            mouse.double_click();
            mouse.press(Button::Right, true);
            mouse.press(Button::Right, false);
            mouse.press(Button::Left, true);
            // Связь оборвалась, пока кнопку держали.
        }
        keys(&["ctrl".into(), "shift".into(), "esc".into()]);
        keys(&["ctrl".into(), "неизвестная".into()]);
        assert_eq!(sent().join(" "), "+L -L +L -L +R -R +L -L +11 +10 +1B -1B -10 -11");
    }

    #[test]
    fn text_is_typed_in_any_language() {
        text(2, "Да!\n😀\u{1b}\t");
        assert_eq!(sent().join(" "), "+08 -08 +08 -08 +Д -Д +а -а +! -! +0D -0D +D83D -D83D +DE00 -DE00");
        text(0, "");
        assert!(sent().is_empty());
    }

    #[test]
    fn cursor_lands_on_the_exact_pixel() {
        // Два монитора: основной и слева от него, как у пользователя с отрицательными координатами.
        let screen = RECT { left: -1920, top: 0, right: 1920, bottom: 1080 };
        for (monitor, origin) in [(RECT { left: 0, ..screen }, 1920), (RECT { right: 0, ..screen }, 0)] {
            for pixel in 0..1920 {
                let (dx, _) = position(monitor, screen, (f64::from(pixel) + 0.5) / 1920.0, 0.0);
                assert_eq!(dx * 3840 / 65536, origin + pixel);
            }
            for pixel in 0..1080 {
                let (_, dy) = position(monitor, screen, 0.0, (f64::from(pixel) + 0.5) / 1080.0);
                assert_eq!(dy * 1080 / 65536, pixel);
            }
            assert_eq!(position(monitor, screen, 1.0, 1.0).0 * 3840 / 65536, origin + 1919, "край не уводит на соседний монитор");
            assert_eq!(position(monitor, screen, 7.0, -3.0), position(monitor, screen, 1.0, 0.0));
        }
        position(screen, screen, f64::NAN, f64::INFINITY);
    }

    /// Настоящие мышь и клавиатура на своём окне поверх остальных. Длится около секунды, курсор возвращает на место.
    #[test]
    #[ignore = "двигает настоящий курсор: запускать, когда за компьютером никого нет"]
    fn real_input_reaches_a_window() {
        use std::{thread::sleep, time::Duration};
        use windows::{
            Win32::{
                Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
                System::SystemInformation::GetTickCount64,
                UI::{
                    Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO, VK_PACKET},
                    WindowsAndMessaging::*,
                },
            },
            core::w,
        };
        static SEEN: Mutex<Vec<(u32, usize)>> = Mutex::new(Vec::new());
        static CHARS: Mutex<Vec<u16>> = Mutex::new(Vec::new());
        unsafe extern "system" fn handle(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
            if message == WM_CHAR {
                CHARS.lock().push(wparam.0 as u16);
            }
            // Буквы от `text` приходят ещё и как клавиша VK_PACKET, здесь важны сами буквы.
            let typed = matches!(message, WM_KEYDOWN | WM_KEYUP) && wparam.0 == usize::from(VK_PACKET.0);
            if !typed && matches!(message, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_KEYDOWN | WM_KEYUP) {
                let key = if matches!(message, WM_KEYDOWN | WM_KEYUP) { wparam.0 } else { 0 };
                SEEN.lock().push((message, key));
            }
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        unsafe {
            let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
            GetLastInputInfo(&mut last).ok().unwrap();
            let idle = (GetTickCount64() as u32).wrapping_sub(last.dwTime) / 1000;
            assert!(idle >= 60, "за компьютером кто-то работает: последний ввод {idle} с назад");

            let class = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(handle), lpszClassName: w!("PCRemoteInput"), ..Default::default() };
            RegisterClassW(&class);
            let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let (left, top) = (width / 2 - 150, height / 2 - 100);
            let style = (WS_EX_TOPMOST | WS_EX_TOOLWINDOW, WS_POPUP);
            let window =
                CreateWindowExW(style.0, class.lpszClassName, w!("PC Remote: проверка"), style.1, left, top, 300, 200, None, None, None, None)
                    .unwrap();
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            let pump = |time: u64| {
                for _ in 0..time / 10 {
                    let mut message = MSG::default();
                    while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                    sleep(Duration::from_millis(10));
                }
            };
            pump(100);
            let (mut before, previous) = (POINT::default(), GetForegroundWindow());
            GetCursorPos(&mut before).unwrap();
            LIVE.store(true, Ordering::Relaxed);

            let monitor = RECT { left: 0, top: 0, right: width, bottom: height };
            let mut mouse = Mouse::default();
            let mut places = Vec::new();
            for (x, y) in [(left + 10, top + 10), (left + 151, top + 99)] {
                mouse.move_to(monitor, (f64::from(x) + 0.5) / f64::from(width), (f64::from(y) + 0.5) / f64::from(height));
                pump(50);
                let mut now = POINT::default();
                GetCursorPos(&mut now).unwrap();
                places.push((now, POINT { x, y }));
            }
            let ours = WindowFromPoint(places[1].0) == window;
            if ours {
                mouse.press(Button::Left, true);
                mouse.press(Button::Left, false);
                pump(700);
                mouse.double_click();
                mouse.press(Button::Right, true);
                mouse.press(Button::Right, false);
                pump(100);
                // Щелчок сделал окно активным, и только тогда клавиши придут ему, а не чужой программе.
                if GetForegroundWindow() == window {
                    keys(&["ctrl".into(), "a".into()]);
                    keys(&["left".into()]);
                    text(1, "Привет, 😀");
                    pump(200);
                }
            }
            LIVE.store(false, Ordering::Relaxed);
            let _ = SetCursorPos(before.x, before.y);
            let _ = SetForegroundWindow(previous);
            let _ = DestroyWindow(window);

            assert!(places.iter().all(|(now, wanted)| now == wanted), "{places:?}");
            assert!(ours, "окно закрыли другим: щелчки не посылались");
            let (down, up, control, a, arrow) = (WM_LBUTTONDOWN, WM_LBUTTONUP, 0x11, 0x41, 0x25);
            let clicks = [(down, 0), (up, 0), (down, 0), (up, 0), (WM_LBUTTONDBLCLK, 0), (up, 0), (WM_RBUTTONDOWN, 0), (WM_RBUTTONUP, 0)];
            let typed = [(WM_KEYDOWN, control), (WM_KEYDOWN, a), (WM_KEYUP, a), (WM_KEYUP, control), (WM_KEYDOWN, arrow), (WM_KEYUP, arrow)];
            let erased = [(WM_KEYDOWN, 0x08), (WM_KEYUP, 0x08)];
            assert_eq!(*SEEN.lock(), [&clicks[..], &typed[..], &erased[..]].concat());
            // Ctrl+A и Backspace тоже дают по знаку: 01 и 08.
            assert_eq!(String::from_utf16_lossy(&CHARS.lock()), "\u{1}\u{8}Привет, 😀");
        }
    }

    #[test]
    fn only_known_keys_are_accepted() {
        assert_eq!(key("c"), Some(VIRTUAL_KEY(0x43)));
        assert_eq!(key("f12"), Some(VIRTUAL_KEY(0x7B)));
        for name in ["", "C", "ы", "f0", "f13", "f1x", "sleep", "volumeup"] {
            assert_eq!(key(name), None, "{name}");
        }
    }
}
