//! Настройки: цвет корпуса, имя компьютера, автозапуск, доступ через интернет, обновление.

use super::{
    App,
    controls::{Style, button, focus_ring, hint, line, toggle},
    look::{self, DANGER, LIGHT, LOOKS, Look, body, display, icon, strong, text},
    within,
};
use crate::{
    Core,
    relay::{Address, Link},
    tray, update,
};
use eframe::egui::{
    self, Align, CornerRadius, CursorIcon, Frame, Key, Label, Layout, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui,
    WidgetInfo, vec2,
};
use parking_lot::Mutex;
use std::{sync::Arc, thread};
use windows_registry::CURRENT_USER;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "PC Remote";
const ROW: f32 = 78.0;

pub struct State {
    name: String,
    /// Строка подключения, пока её вводят.
    relay: String,
    autostart: bool,
    update: Arc<Mutex<Update>>,
    error: Option<String>,
}

#[derive(Clone)]
enum Update {
    Unknown,
    Checking,
    Latest,
    Available(update::Update),
    Installing,
    Failed(String),
}

impl State {
    pub fn new(core: &Core) -> Self {
        Self {
            name: core.store.get().computer_name.clone(),
            relay: String::new(),
            autostart: CURRENT_USER.open(RUN_KEY).and_then(|key| key.get_string(RUN_NAME)).is_ok_and(|command| command == autostart_command()),
            update: Arc::new(Mutex::new(Update::Unknown)),
            error: None,
        }
    }

    pub fn failed(&mut self, error: String) {
        self.error = Some(error);
    }
}

/// Запись с другим путём (программу перенесли, или это прежняя версия) автозапуском этого файла не считается.
fn autostart_command() -> String {
    let program = std::env::current_exe().unwrap_or_default();
    format!("\"{}\" --background", program.display())
}

fn set_autostart(enabled: bool) -> Result<(), String> {
    let key = CURRENT_USER.create(RUN_KEY).map_err(|error| error.message())?;
    let changed = if enabled { key.set_string(RUN_NAME, autostart_command()) } else { key.remove_value(RUN_NAME) };
    changed.map_err(|error| error.message())
}

impl App {
    pub(super) fn preferences(&mut self, ui: &mut Ui, area: Rect) {
        let (header, rest) = area.split_top_bottom_at_y(area.top() + 68.0);
        line(ui, header, text("Настройки", display(28.0), self.look.ink));
        let screen = rest.with_min_y(rest.top() + 6.0);
        self.look.paint_screen(ui.painter(), screen, 30.0);
        within(ui, screen.shrink2(vec2(28.0, 14.0)), Layout::top_down(Align::Min), |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if let Some(error) = &self.preferences.error {
                    ui.add_space(10.0);
                    hint(ui, &format!("{}  {error}", icon::WARNING), DANGER);
                }
                self.color(ui);
                self.name(ui);
                self.autostart(ui);
                self.relay(ui);
                self.updates(ui);
                ui.add_space(18.0);
                let reach = match self.core().link() {
                    Link::Off => "и не выходит за пределы вашей сети",
                    _ => "от телефона до компьютера: сервер передаёт его, но прочитать не может",
                };
                let safety = format!("Подключиться может только телефон, который вы добавили по QR-коду. Соединение зашифровано {reach}.");
                hint(ui, &safety, LIGHT.gamma_multiply(0.62));
            });
        });
    }

    fn color(&mut self, ui: &mut Ui) {
        let current = self.core().store.get().accent_id.clone();
        let label = LOOKS.iter().find(|(id, ..)| *id == current).unwrap_or(&LOOKS[0]).1;
        row(ui, "Цвет корпуса", label, |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for (id, label, look) in LOOKS.iter().rev() {
                let (rect, response) = ui.allocate_exact_size(vec2(46.0, 46.0), Sense::click());
                let selected = *id == current;
                let grow = ui.ctx().animate_bool_with_time(response.id, response.hovered(), 0.12);
                let case = rect.shrink(4.0 - 2.0 * grow);
                look::gradient(ui.painter(), case, 13.0, look.case);
                let screen = Rect::from_center_size(case.center() - vec2(0.0, 2.0), case.size() * vec2(0.62, 0.42));
                ui.painter().rect_filled(screen, CornerRadius::same(5), look.screen);
                if selected {
                    ui.painter().rect_stroke(rect.expand(1.0), CornerRadius::same(17), Stroke::new(2.5, LIGHT), StrokeKind::Inside);
                }
                focus_ring(ui, &response, rect, 16.0, LIGHT.gamma_multiply(0.7));
                response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, label));
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.save(|settings| settings.accent_id = (*id).to_owned());
                }
            }
        });
    }

    fn name(&mut self, ui: &mut Ui) {
        let saved = self.core().store.get().computer_name.clone();
        row(ui, "Имя компьютера", "Его видно на телефоне", |ui| {
            let name = self.preferences.name.trim().to_owned();
            let changed = name != saved && !name.is_empty();
            let response = field(ui, &self.look, &mut self.preferences.name, 64, "Имя компьютера", "");
            ui.add_space(10.0);
            let pressed = changed && button(ui, &self.look, Style::Vivid, "", "Сохранить").clicked();
            let entered = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (pressed || entered) && changed && self.save(|settings| settings.computer_name = name.clone()) {
                self.preferences.name = name;
                self.core().advertise();
            }
        });
    }

    fn autostart(&mut self, ui: &mut Ui) {
        row(ui, "Запускать вместе с Windows", "Откроется в трее, без окна", |ui| {
            let mut enabled = self.preferences.autostart;
            if toggle(ui, &self.look, &mut enabled, "Запускать вместе с Windows").changed() {
                match set_autostart(enabled) {
                    Ok(()) => self.preferences.autostart = enabled,
                    Err(error) => self.preferences.failed(format!("Не удалось изменить автозапуск: {error}")),
                }
            }
        });
    }

    /// Строку подключения выдаёт плагин PC Remote на сервере пользователя.
    fn relay(&mut self, ui: &mut Ui) {
        let saved = self.core().store.get().relay.as_deref().and_then(Address::parse);
        let (link, typed) = (self.core().link(), self.preferences.relay.trim().to_owned());
        let wrong = !typed.is_empty() && Address::parse(&typed).is_none();
        let about = match (&saved, &link) {
            (None, _) if wrong => "Это не строка подключения".into(),
            (None, _) => "Строка из плагина PC Remote".into(),
            (Some(address), Link::Ready) => format!("На связи с {}", address.host),
            (Some(_), Link::Failed(_)) => "Нет связи, пробуем снова".into(),
            (Some(address), _) => format!("Подключаемся к {}", address.host),
        };
        let mut change = None;
        row(ui, "Доступ через интернет", &about, |ui| {
            if saved.is_some() {
                change = button(ui, &self.look, Style::Quiet, "", "Отключить").clicked().then_some(None);
                return;
            }
            let response = field(ui, &self.look, &mut self.preferences.relay, 300, "Строка подключения из плагина PC Remote", "https://…");
            ui.add_space(10.0);
            let ready = !typed.is_empty() && !wrong;
            let pressed = ready && button(ui, &self.look, Style::Vivid, "", "Подключить").clicked();
            let entered = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            change = ((pressed || entered) && ready).then_some(Some(typed));
        });
        if let (Some(_), Link::Failed(reason)) = (&saved, &link) {
            ui.add_space(12.0);
            hint(ui, reason, DANGER);
        }
        if let Some(relay) = change
            && self.save(|settings| settings.relay = relay)
        {
            self.preferences.relay.clear();
            self.core().relay_changed.notify_one();
        }
    }

    fn updates(&mut self, ui: &mut Ui) {
        let state = self.preferences.update.lock().clone();
        let about = match &state {
            Update::Unknown | Update::Failed(_) => String::new(),
            Update::Checking => "Проверяем обновления".into(),
            Update::Latest => "Это последняя версия".into(),
            Update::Available(update) => format!("Доступна версия {}", update.version),
            Update::Installing => "Скачиваем и проверяем обновление".into(),
        };
        let busy = matches!(state, Update::Checking | Update::Installing);
        row(ui, concat!("Версия ", env!("CARGO_PKG_VERSION")), &about, |ui| {
            ui.add_enabled_ui(!busy, |ui| match &state {
                Update::Available(update) => {
                    if button(ui, &self.look, Style::Vivid, icon::DOWNLOAD, "Установить")
                        .on_hover_text("PC Remote скачает новую версию и перезапустится")
                        .clicked()
                    {
                        let update = update.clone();
                        self.in_background(ui.ctx(), Update::Installing, move || match update::install(&update) {
                            Ok(()) => {
                                tray::quit();
                                Update::Installing
                            }
                            Err(error) => Update::Failed(error),
                        });
                    }
                }
                _ => {
                    if button(ui, &self.look, Style::Quiet, icon::REFRESH, "Проверить обновления").clicked() {
                        self.in_background(ui.ctx(), Update::Checking, || match update::check() {
                            Ok(Some(update)) => Update::Available(update),
                            Ok(None) => Update::Latest,
                            Err(error) => Update::Failed(error),
                        });
                    }
                }
            });
        });
        let (details, color) = match &state {
            Update::Available(update) => (update.notes.trim(), LIGHT.gamma_multiply(0.72)),
            Update::Failed(error) => (error.as_str(), DANGER),
            _ => return,
        };
        ui.add_space(12.0);
        hint(ui, details, color);
    }

    fn in_background(&self, context: &egui::Context, now: Update, work: impl FnOnce() -> Update + Send + 'static) {
        let (state, context) = (self.preferences.update.clone(), context.clone());
        *state.lock() = now;
        thread::spawn(move || {
            let result = work();
            *state.lock() = result;
            context.request_repaint();
        });
    }
}

/// Поле ввода в строке настроек.
fn field(ui: &mut Ui, look: &Look, value: &mut String, limit: usize, name: &str, example: &str) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(270.0, 42.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(14), LIGHT.gamma_multiply(0.09));
    let example = text(example, body(15.0), LIGHT.gamma_multiply(0.4));
    let edit = TextEdit::singleline(value).hint_text(example).char_limit(limit).font(body(15.0)).text_color(LIGHT).frame(Frame::NONE);
    let response = within(ui, rect.shrink2(vec2(14.0, 0.0)), Layout::left_to_right(Align::Center), |ui| ui.add(edit.desired_width(242.0)));
    response.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, name));
    focus_ring(ui, &response, rect.shrink(3.0), 11.0, look.case[0]);
    response
}

/// Строка настроек: слева название и пояснение, справа управление.
fn row(ui: &mut Ui, title: &str, about: &str, controls: impl FnOnce(&mut Ui)) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    ui.painter().hline(area.x_range(), area.bottom(), Stroke::new(1.0, LIGHT.gamma_multiply(0.08)));
    let used = within(ui, area, Layout::right_to_left(Align::Center), |ui| {
        controls(ui);
        ui.min_rect().left()
    });
    let words = Rect::from_min_max(area.min, egui::pos2(used - 16.0, area.bottom()));
    within(ui, words.shrink2(vec2(0.0, if about.is_empty() { 28.0 } else { 18.0 })), Layout::top_down(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add(Label::new(text(title, strong(15.5), LIGHT)).truncate().selectable(false));
        if !about.is_empty() {
            ui.add(Label::new(text(about, body(13.5), LIGHT.gamma_multiply(0.66))).truncate().selectable(false));
        }
    });
}
