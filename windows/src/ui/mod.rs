//! Главное окно. Живёт только пока показано: при закрытии освобождает видеопамять, а сервер работает дальше.

mod controls;
mod home;
mod look;
mod phones;
mod preferences;
mod widget;

use crate::{Core, monitor::Sample, tray};
use controls::{Style, button, tabs};
use eframe::{
    CreationContext, NativeOptions,
    egui::{
        self, Color32, CornerRadius, FontId, IconData, Layout, Rect, Stroke, TextStyle, Ui, UiBuilder, ViewportBuilder, ViewportCommand, ViewportId,
        Visuals, vec2,
    },
};
use look::{Look, icon};
use parking_lot::Mutex;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    collections::{HashMap, VecDeque},
    ffi::c_void,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{COLORREF, HWND, LPARAM, WPARAM},
    Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_CLOAK, DWMWA_TEXT_COLOR, DwmSetWindowAttribute},
    System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize},
    UI::WindowsAndMessaging::{ICON_BIG, ICON_SMALL, SM_CXICON, SM_CXSMICON, SendMessageW, WM_SETICON},
};

/// Показатели снимаются раз в две секунды, график показывает последнюю минуту.
const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);
const SPAN: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    Phones,
    Settings,
}

/// Общее для главного окна и виджета.
struct Shared {
    core: Arc<Core>,
    history: Mutex<VecDeque<(Instant, Arc<Sample>)>>,
    look: Mutex<Look>,
    main_visible: AtomicBool,
    /// Окно закрыто, фоновому потоку пора завершиться. Сам он этого не узнает: контекст egui и виджет держат друг друга.
    closed: AtomicBool,
    /// Где открыт виджет; `None`, пока он убран.
    widget_place: Mutex<Option<egui::Pos2>>,
}

struct App {
    shared: Arc<Shared>,
    window: HWND,
    page: Page,
    look: Look,
    phones: phones::State,
    preferences: preferences::State,
    /// Числа на экране, которые плавно догоняют показатели.
    numbers: HashMap<String, f32>,
    /// Первый кадр окна, которое нужно только ради виджета: его надо спрятать до появления на экране.
    cloaked: bool,
    #[cfg(feature = "demo")]
    shots: usize,
}

#[cfg(feature = "demo")]
pub fn widget_id() -> ViewportId {
    widget::id()
}

/// Показывает окно и виджет; возвращается, когда закрыты оба или выбран выход.
pub fn run(core: &Arc<Core>, show_main: bool) -> eframe::Result {
    let options = NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("PC Remote")
            .with_inner_size([1040.0, 720.0])
            .with_min_inner_size([820.0, 600.0])
            .with_icon(IconData::default())
            // Прозрачность нужна виджету, а формат кадра у всех окон общий.
            .with_transparent(true),
        centered: true,
        ..Default::default()
    };
    let owner = core.clone();
    let result = eframe::run_native("PC Remote", options, Box::new(move |context| Ok(Box::new(App::new(context, owner, show_main)))));
    core.set_window(None);
    // Драйвер видеокарты и после закрытия окна держит около ста мегабайт. В трее они не нужны: возвращаем их системе.
    let _ = unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
    result
}

impl App {
    fn new(context: &CreationContext<'_>, core: Arc<Core>, show_main: bool) -> Self {
        let window = match context.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => HWND(handle.hwnd.get() as *mut c_void),
            _ => HWND::default(),
        };
        unsafe {
            for (kind, size) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
                SendMessageW(window, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(tray::app_icon(size).0 as isize)));
            }
        }
        if !show_main {
            set_attribute(window, DWMWA_CLOAK, 1);
        }
        look::install_fonts(&context.egui_ctx);
        let look = look::find(&core.store.get().accent_id);
        core.set_window(Some(context.egui_ctx.clone()));
        let shared = Arc::new(Shared {
            core: core.clone(),
            history: Mutex::default(),
            look: Mutex::new(look),
            main_visible: AtomicBool::new(show_main),
            closed: AtomicBool::new(false),
            widget_place: Mutex::default(),
        });
        #[cfg(not(feature = "demo"))]
        watch_metrics(shared.clone(), context.egui_ctx.clone());
        #[cfg(feature = "demo")]
        {
            *shared.history.lock() = crate::demo::history();
        }
        let app = Self {
            page: Page::Home,
            look,
            phones: phones::State::default(),
            preferences: preferences::State::new(&core),
            numbers: HashMap::new(),
            cloaked: !show_main,
            #[cfg(feature = "demo")]
            shots: 0,
            shared,
            window,
        };
        app.apply_look(&context.egui_ctx);
        app
    }

    fn core(&self) -> &Arc<Core> {
        &self.shared.core
    }

    fn set_visible(&self, context: &egui::Context, visible: bool) {
        self.shared.main_visible.store(visible, Ordering::Relaxed);
        context.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(visible));
        if visible {
            context.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Minimized(false));
            context.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
        }
    }

    /// Красит заголовок окна в цвет корпуса (Windows 11) и настраивает стандартные элементы egui.
    fn apply_look(&self, context: &egui::Context) {
        set_attribute(self.window, DWMWA_CAPTION_COLOR, colorref(self.look.case[0]));
        set_attribute(self.window, DWMWA_TEXT_COLOR, colorref(self.look.ink));
        let look = self.look;
        context.all_styles_mut(move |style| {
            style.visuals = Visuals::dark();
            style.visuals.window_fill = look.screen;
            style.visuals.window_stroke = Stroke::new(1.0, look::LIGHT.gamma_multiply(0.16));
            style.visuals.menu_corner_radius = CornerRadius::same(16);
            style.visuals.selection.bg_fill = look.case[1].gamma_multiply(0.55);
            style.visuals.text_cursor.stroke = Stroke::new(2.0, look.case[0]);
            style.visuals.override_text_color = Some(look::LIGHT);
            for font in [TextStyle::Body, TextStyle::Button, TextStyle::Small] {
                style.text_styles.insert(font, FontId::proportional(14.0));
            }
        });
    }

    /// Плавно перекрашивает корпус, когда выбран другой цвет.
    fn follow_accent(&mut self, context: &egui::Context) {
        let wanted = look::find(&self.core().store.get().accent_id);
        if self.look == wanted {
            return;
        }
        let step = 1.0 - (-context.input(|i| i.stable_dt).min(0.05) * 11.0).exp();
        let next = self.look.towards(&wanted, step);
        // Восьмибитные цвета у самой цели перестают меняться: дальше остаётся поставить точное значение.
        self.look = if next == self.look { wanted } else { next };
        *self.shared.look.lock() = self.look;
        self.apply_look(context);
        context.request_repaint();
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Relaxed);
        self.core().pairing.cancel();
    }
}

impl eframe::App for App {
    fn logic(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        if tray::is_quitting() {
            return context.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
        }
        if std::mem::take(&mut self.cloaked) {
            self.set_visible(context, false);
        }
        if tray::take_open() {
            set_attribute(self.window, DWMWA_CLOAK, 0);
            self.set_visible(context, true);
        }
        // Пока открыт виджет, главное окно прячется, а не закрывается: иначе закрылся бы и виджет.
        let closing = context.input(|i| i.viewport().close_requested());
        if closing && self.core().store.get().show_desktop_widget {
            context.send_viewport_cmd(ViewportCommand::CancelClose);
            self.set_visible(context, false);
            self.phones.close(&self.shared.core);
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let context = ui.ctx().clone();
        let widget = self.core().store.get().show_desktop_widget;
        let visible = self.shared.main_visible.load(Ordering::Relaxed);
        if widget {
            widget::show(&context, &self.shared);
        } else {
            self.shared.widget_place.lock().take();
        }
        if !visible {
            if !widget {
                context.send_viewport_cmd(ViewportCommand::Close);
            }
            return;
        }
        #[cfg(feature = "demo")]
        self.play(&context);
        self.follow_accent(&context);

        let window = ui.max_rect();
        self.look.paint_case(ui.painter(), window);
        let area = Rect::from_min_max(window.min + vec2(28.0, 12.0), window.max - vec2(28.0, 28.0));
        let (navigation, page) = area.split_top_bottom_at_y(area.top() + 52.0);
        self.navigation(ui, navigation, widget);
        match self.page {
            Page::Home => self.home(ui, page),
            Page::Phones => self.phones(ui, page),
            Page::Settings => self.preferences(ui, page),
        }
    }

    fn clear_color(&self, _visuals: &Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }
}

impl App {
    fn navigation(&mut self, ui: &mut Ui, area: Rect, widget: bool) {
        let look = self.look;
        let before = self.page;
        tabs(ui, &look, area, &mut self.page, &[(Page::Home, "Главная"), (Page::Phones, "Телефоны"), (Page::Settings, "Настройки")]);
        if before == Page::Phones && self.page != Page::Phones {
            self.phones.close(&self.shared.core);
        }
        within(ui, area, Layout::right_to_left(egui::Align::Center), |ui| {
            let (style, label) =
                if widget { (Style::Ink, "Убрать виджет") } else { (Style::Glass, "Виджет на рабочий стол") };
            if button(ui, &look, style, icon::WIDGET, label).clicked() {
                self.save(|settings| settings.show_desktop_widget = !widget);
            }
        });
    }

    /// Переключает экраны для снимков.
    #[cfg(feature = "demo")]
    fn play(&mut self, context: &egui::Context) {
        use crate::demo::Scene;
        let Some((scene, accent)) = crate::demo::scene(context, &mut self.shots) else { return };
        *self.shared.history.lock() = crate::demo::history();
        let changed = self.core().store.get().accent_id != accent;
        if changed {
            self.save(|settings| settings.accent_id = accent.into());
        }
        match scene {
            Scene::Home | Scene::Widget => self.page = Page::Home,
            Scene::Settings => self.page = Page::Settings,
            Scene::Relay if self.core().store.get().relay.is_none() => {
                self.save(|settings| settings.relay = Some("https://pc.example/tunnel#demo".into()));
                self.core().set_link(crate::relay::Link::Ready);
            }
            Scene::Pairing if self.page != Page::Phones => self.add_phone(),
            Scene::Empty if !self.core().store.get().devices.is_empty() => {
                self.save(|settings| settings.devices.clear());
            }
            Scene::Small => {
                self.page = Page::Home;
                context.send_viewport_cmd(ViewportCommand::InnerSize(vec2(820.0, 600.0)));
                for (_, sample) in self.shared.history.lock().iter_mut() {
                    let sample = Arc::make_mut(sample);
                    let second = crate::monitor::Metrics {
                        id: "gpu2".into(),
                        name: "NVIDIA GeForce RTX 4070 Ti SUPER 16GB Founders".into(),
                        ..sample.gpus[0].clone()
                    };
                    sample.gpus.push(second);
                }
                if self.core().store.get().devices.is_empty() {
                    self.save(|settings| {
                        settings.computer_name = "Очень длинное имя домашнего компьютера в гостиной".into();
                        settings.devices = ["Xiaomi 14 Ultra 微信", "Galaxy S24", "Pixel 9", "Четвёртый"].map(crate::demo::phone).into();
                    });
                }
            }
            _ => {}
        }
    }

    /// Сохраняет настройки; об ошибке сообщает страница настроек.
    fn save(&mut self, change: impl FnOnce(&mut crate::settings::Settings)) -> bool {
        match self.shared.core.store.update(change) {
            Ok(()) => true,
            Err(error) => {
                self.preferences.failed(format!("Не удалось сохранить настройки: {error}"));
                self.page = Page::Settings;
                false
            }
        }
    }
}

/// Снимает показатели в фоне, пока живы окно или виджет, и перерисовывает то, что видно.
fn watch_metrics(shared: Arc<Shared>, context: egui::Context) {
    thread::spawn(move || {
        while !shared.closed.load(Ordering::Relaxed) {
            let sample = shared.core.monitor.sample();
            let now = Instant::now();
            {
                let mut history = shared.history.lock();
                history.push_back((now, sample));
                history.retain(|(at, _)| now - *at < SPAN + 3 * SAMPLE_INTERVAL);
            }
            if shared.main_visible.load(Ordering::Relaxed) {
                context.request_repaint_of(ViewportId::ROOT);
            }
            context.request_repaint_of(widget::id());
            thread::sleep(SAMPLE_INTERVAL);
        }
    });
}

/// Раскладывает содержимое в заданном прямоугольнике, не сдвигая соседей.
fn within<R>(ui: &mut Ui, area: Rect, layout: Layout, content: impl FnOnce(&mut Ui) -> R) -> R {
    content(&mut ui.new_child(UiBuilder::new().max_rect(area).layout(layout)))
}

fn set_attribute(window: HWND, attribute: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE, value: u32) {
    // Windows 10 не знает части атрибутов; там заголовок просто останется стандартным.
    let _ = unsafe { DwmSetWindowAttribute(window, attribute, (&raw const value).cast(), size_of::<u32>() as u32) };
}

fn colorref(color: Color32) -> u32 {
    COLORREF(u32::from_le_bytes([color.r(), color.g(), color.b(), 0])).0
}
