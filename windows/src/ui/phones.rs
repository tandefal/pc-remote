//! Телефоны: список с доступом и сопряжение по QR-коду.

use super::{
    App, Page,
    controls::{Style, button, hint, line, named, paint_icon, paint_phone},
    look::{LIGHT, body, display, icon, strong, text},
    within,
};
use crate::{
    Core, Server, clock,
    net::{self, Adapter},
    pairing::LIFETIME,
};
use eframe::egui::{
    Align, Color32, CornerRadius, Label, Layout, Mesh, Popup, Rect, Role, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use qrcodegen::{QrCode, QrCodeEcc};
use std::{sync::Arc, time::Duration};

const PANEL: f32 = 336.0;
const ROW: f32 = 76.0;

#[derive(Default)]
pub struct State {
    panel: Option<Panel>,
    /// Телефон, для которого спрашиваем подтверждение.
    unpairing: Option<String>,
}

struct Panel {
    adapters: Vec<Adapter>,
    selected: usize,
    code: Option<QrCode>,
}

impl State {
    /// Вместе с панелью гаснет и код: пока его не видно, по нему нельзя подключиться.
    pub fn close(&mut self, core: &Core) {
        core.pairing.cancel();
        *self = Self::default();
    }
}

impl Panel {
    fn open(core: &Arc<Core>) -> Self {
        let mut panel = Self { adapters: net::adapters(), selected: 0, code: None };
        panel.renew(core);
        panel
    }

    fn renew(&mut self, core: &Arc<Core>) {
        let payload = self.adapters.get(self.selected).map(|adapter| core.pairing.start(core, adapter));
        self.code = payload.and_then(|payload| QrCode::encode_text(&payload, QrCodeEcc::Medium).ok());
    }
}

impl App {
    pub(super) fn add_phone(&mut self) {
        self.page = Page::Phones;
        self.phones.panel = Some(Panel::open(&self.shared.core));
    }

    pub(super) fn phones(&mut self, ui: &mut Ui, area: Rect) {
        let (header, rest) = area.split_top_bottom_at_y(area.top() + 68.0);
        line(ui, header.with_max_x(header.right() - 240.0), text("Телефоны", display(28.0), self.look.ink));
        if self.phones.panel.is_none() {
            within(ui, header, Layout::right_to_left(Align::Center), |ui| {
                if button(ui, &self.look, Style::Ink, icon::PLUS, "Добавить телефон").clicked() {
                    self.add_phone();
                }
            });
        }
        let mut list = rest.with_min_y(rest.top() + 6.0);
        if self.phones.panel.is_some() {
            let panel = list.with_min_x(list.right() - PANEL);
            list.max.x = panel.left() - 20.0;
            self.pairing(ui, panel);
        }
        self.look.paint_screen(ui.painter(), list, 30.0);
        within(ui, list.shrink2(vec2(26.0, 14.0)), Layout::top_down(Align::Min), |ui| {
            ScrollArea::vertical().id_salt("телефоны").auto_shrink(false).show(ui, |ui| self.devices(ui));
        });
    }

    fn devices(&mut self, ui: &mut Ui) {
        let devices = self.core().store.get().devices.clone();
        if devices.is_empty() {
            ui.add_space(14.0);
            hint(ui, "Здесь появятся телефоны, которым вы разрешили управлять компьютером.", LIGHT.gamma_multiply(0.72));
        }
        for device in devices {
            let online = self.core().online.lock().contains_key(&device.id);
            let watching = self.core().screens.lock().get(&device.id).is_some_and(|session| !session.is_finished());
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
            let glyph = Rect::from_center_size(pos2(row.left() + 16.0, row.center().y), vec2(30.0, 50.0));
            let lit = ui.ctx().animate_bool_with_time(ui.scope_id().with(&device.id), online, 0.35);
            ui.painter().rect_filled(glyph.expand(1.5), CornerRadius::same(11), LIGHT.gamma_multiply(0.22));
            paint_phone(ui.painter(), &self.look, glyph, lit, self.look.case[0]);

            let asking = self.phones.unpairing.as_ref() == Some(&device.id);
            let words = Rect::from_min_max(pos2(row.left() + 50.0, row.top()), pos2(row.right() - if asking { 232.0 } else { 124.0 }, row.bottom()));
            let status = match (asking, online, device.last_seen_utc.as_deref().and_then(clock::describe)) {
                (true, ..) => "Доступ прекратится сразу".into(),
                _ if watching => "Смотрит на экран компьютера".into(),
                (_, true, _) => "На связи".into(),
                (_, _, Some(time)) => format!("Подключался {time}"),
                (_, _, None) => "Ещё не подключался".into(),
            };
            line(ui, Rect::from_min_size(words.min + vec2(0.0, 15.0), vec2(words.width(), 24.0)), text(&device.name, strong(16.5), LIGHT));
            let color = if (online || watching) && !asking { self.look.lines[0] } else { LIGHT.gamma_multiply(0.66) };
            line(ui, Rect::from_min_size(words.min + vec2(0.0, 39.0), vec2(words.width(), 20.0)), text(status, body(13.5), color));

            within(ui, row, Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if !asking {
                    let response = button(ui, &self.look, Style::Quiet, "", "Отвязать");
                    if named(response, Role::Button, &format!("Отвязать {}", device.name)).clicked() {
                        self.phones.unpairing = Some(device.id.clone());
                    }
                    return;
                }
                if button(ui, &self.look, Style::Danger, "", "Отвязать").clicked() {
                    self.save(|settings| settings.devices.retain(|d| d.id != device.id));
                    if let Some(session) = self.core().screens.lock().remove(&device.id) {
                        session.abort();
                    }
                    self.phones.unpairing = None;
                }
                if button(ui, &self.look, Style::Quiet, "", "Отмена").clicked() {
                    self.phones.unpairing = None;
                }
            });
        }
    }

    /// Белая наклейка на корпусе с кодом сопряжения.
    fn pairing(&mut self, ui: &mut Ui, area: Rect) {
        let core = self.shared.core.clone();
        let ink = self.look.ink;
        ui.painter().rect_filled(area, CornerRadius::same(30), Color32::WHITE);
        let mut close = false;
        within(ui, area.shrink2(vec2(24.0, 18.0)), Layout::top_down(Align::Min), |ui| {
            ui.horizontal(|ui| {
                ui.add(Label::new(text("Новый телефон", display(17.0), ink)).selectable(false));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                    let t = ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), 0.12);
                    ui.painter().circle_filled(rect.center(), 16.0, ink.gamma_multiply(0.07 + 0.10 * t));
                    paint_icon(ui.painter(), rect.center(), icon::CLOSE, 15.0, ink);
                    close = named(response, Role::Button, "Закрыть").clicked();
                });
            });
            ui.add_space(6.0);
            ScrollArea::vertical().id_salt("сопряжение").auto_shrink(false).show(ui, |ui| {
                if let Some(name) = core.pairing.paired() {
                    close |= self.paired(ui, &name);
                } else if let Server::Failed(reason) = core.server() {
                    hint(ui, &reason, ink);
                } else {
                    self.code(ui, &core);
                }
            });
        });
        if close {
            self.phones.close(&core);
        }
    }

    fn paired(&self, ui: &mut Ui, name: &str) -> bool {
        ui.add_space(54.0);
        ui.vertical_centered(|ui| {
            ui.add(Label::new(text(icon::DONE, body(84.0), self.look.case[1])).selectable(false));
            ui.add_space(10.0);
            ui.add(Label::new(text(format!("{name} добавлен"), strong(18.0), self.look.ink)).wrap().selectable(false));
            hint(ui, "Теперь этот телефон управляет компьютером.", self.look.ink.gamma_multiply(0.72));
            ui.add_space(18.0);
            button(ui, &self.look, Style::Ink, "", "Готово").clicked()
        })
        .inner
    }

    fn code(&mut self, ui: &mut Ui, core: &Arc<Core>) {
        let look = self.look;
        let Some(panel) = &mut self.phones.panel else { return };
        let remaining = core.pairing.remaining();
        hint(ui, "Откройте PC Remote на телефоне и нажмите «Сканировать QR-код».", look.ink.gamma_multiply(0.80));
        ui.add_space(12.0);

        let side = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(vec2(side, 256.0), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::Image, true, "QR-код для сопряжения"));
        match (&panel.code, remaining) {
            (Some(code), Some(_)) => paint_code(ui, rect, code),
            (Some(_), None) => {
                ui.painter().rect_filled(rect, CornerRadius::same(20), look.ink.gamma_multiply(0.06));
                within(ui, rect.shrink2(vec2(20.0, 84.0)), Layout::top_down(Align::Center), |ui| {
                    ui.add(Label::new(text("Код истёк", strong(17.0), look.ink)).selectable(false));
                    ui.add_space(8.0);
                    if button(ui, &look, Style::Ink, icon::REFRESH, "Показать новый").clicked() {
                        *panel = Panel::open(core);
                    }
                });
            }
            (None, _) => {
                let offline = "Нет подключения к сети. Подключите компьютер к роутеру кабелем или по Wi-Fi и откройте эту панель заново.";
                ui.put(rect, Label::new(text(offline, body(14.0), look.ink)).wrap().selectable(false));
            }
        }
        if let Some(remaining) = remaining.filter(|_| panel.code.is_some()) {
            let bar = ui.allocate_exact_size(vec2(side, 20.0), Sense::hover()).0;
            let track = Rect::from_center_size(bar.center(), vec2(side, 5.0));
            ui.painter().rect_filled(track, CornerRadius::same(2), look.ink.gamma_multiply(0.10));
            let left = track.with_max_x(track.left() + track.width() * remaining.as_secs_f32() / LIFETIME.as_secs_f32());
            ui.painter().rect_filled(left, CornerRadius::same(2), look.case[1]);
            let seconds = remaining.as_secs();
            hint(ui, &format!("Код действует ещё {}:{:02}", seconds / 60, seconds % 60), look.ink.gamma_multiply(0.72));
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        ui.add_space(10.0);

        if let Some(current) = panel.adapters.get(panel.selected) {
            let (rect, response) = ui.allocate_exact_size(vec2(side, 46.0), Sense::click());
            let t = ui.ctx().animate_bool_with_time(response.id, response.hovered(), 0.12);
            ui.painter().rect_filled(rect, CornerRadius::same(14), look.ink.gamma_multiply(0.06 + 0.06 * t));
            if response.has_focus() {
                ui.painter().rect_stroke(rect, CornerRadius::same(14), Stroke::new(2.0, look.ink), StrokeKind::Inside);
            }
            let words = Rect::from_min_max(rect.min + vec2(14.0, 0.0), rect.max - vec2(36.0, 0.0));
            line(ui, words, text(describe(current), strong(14.0), look.ink));
            paint_icon(ui.painter(), pos2(rect.right() - 20.0, rect.center().y), icon::DOWN, 14.0, look.ink);
            let response = named(response, Role::ComboBox, &format!("Сеть: {}", describe(current)));
            let mut chosen = None;
            Popup::menu(&response).width(side).show(|ui| {
                for (i, adapter) in panel.adapters.iter().enumerate() {
                    if ui.selectable_label(i == panel.selected, describe(adapter)).clicked() {
                        chosen = Some(i);
                    }
                }
            });
            if let Some(chosen) = chosen {
                panel.selected = chosen;
                panel.renew(core);
            }
        }
        ui.add_space(6.0);
        hint(
            ui,
            "Телефон должен быть в той же сети. Если он не видит компьютер, разрешите PC Remote в брандмауэре Windows.",
            look.ink.gamma_multiply(0.66),
        );
    }
}

fn describe(adapter: &Adapter) -> String {
    format!("{}, {}", adapter.name, adapter.hosts().join(", "))
}

/// Модули кода занимают целое число пикселей, чтобы камера видела ровную сетку.
fn paint_code(ui: &Ui, area: Rect, code: &QrCode) {
    let scale = ui.ctx().pixels_per_point();
    let cell = (area.size().min_elem() * scale / code.size() as f32).floor() / scale;
    let side = cell * code.size() as f32;
    let origin = ((area.center() - vec2(side, side) / 2.0).to_vec2() * scale).round() / scale;
    let mut mesh = Mesh::default();
    for y in 0..code.size() {
        for x in (0..code.size()).filter(|&x| code.get_module(x, y)) {
            mesh.add_colored_rect(Rect::from_min_size(pos2(x as f32, y as f32) * cell + origin, vec2(cell, cell)), Color32::BLACK);
        }
    }
    ui.painter().add(Shape::mesh(mesh));
}
