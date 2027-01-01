//! Кнопки, переключатели и мелкие элементы. Все доступны с клавиатуры и для экранного диктора.

use super::{
    look::{self, LIGHT, Look, body, display, strong, text},
    within,
};
use eframe::{
    egui::{
        Align, Align2, Color32, CornerRadius, CursorIcon, Label, Layout, Painter, Pos2, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, Vec2,
        WidgetInfo, WidgetText, pos2, vec2,
    },
    epaint::RectShape,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    /// Главное действие на корпусе: тёмная клавиша.
    Ink,
    /// Второстепенное действие на корпусе: полупрозрачная клавиша.
    Glass,
    /// Главное действие на экране: клавиша цвета корпуса.
    Vivid,
    /// Второстепенное действие на экране.
    Quiet,
    /// Действие, которое нельзя отменить.
    Danger,
}

impl Style {
    fn colors(self, look: &Look) -> (Color32, Color32) {
        match self {
            Self::Ink => (look.ink, look.case[0]),
            Self::Glass => (Color32::from_white_alpha(88), look.ink),
            Self::Vivid => (look.case[0], look.ink),
            Self::Quiet => (LIGHT.gamma_multiply(0.11), LIGHT),
            Self::Danger => (look::DANGER, look.screen),
        }
    }
}

pub fn button(ui: &mut Ui, look: &Look, style: Style, icon: &str, label: &str) -> Response {
    let (fill, color) = style.colors(look);
    let caption = ui.painter().layout_no_wrap(label.to_owned(), strong(14.5), color);
    let glyph = if icon.is_empty() { 0.0 } else { 27.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(caption.size().x + glyph + 36.0, 40.0), Sense::click());
    let opacity = if ui.is_enabled() { 1.0 } else { 0.45 };
    let rect = press(ui, &response, rect);
    ui.painter().rect_filled(rect, CornerRadius::same(20), highlight(ui, &response, fill).gamma_multiply(opacity));
    let content = rect.shrink2(vec2(18.0, 0.0));
    if !icon.is_empty() {
        paint_icon(ui.painter(), content.left_center() + vec2(8.0, 0.0), icon, 19.0, color);
    }
    ui.painter().galley(pos2(content.left() + glyph, rect.center().y - caption.size().y / 2.0), caption, color);
    focus_ring(ui, &response, rect, 20.0, color);
    named(response, Role::Button, label)
}

/// Ставит значок по его видимым границам: у шрифта значков они не совпадают со строкой текста.
pub fn paint_icon(painter: &Painter, center: Pos2, icon: &str, size: f32, color: Color32) {
    let galley = painter.layout_no_wrap(icon.to_owned(), body(size), color);
    painter.galley(center - galley.mesh_bounds.center().to_vec2(), galley, color);
}

/// Описание для диктора; нужно кнопкам без подписи и там, где подпись без контекста непонятна.
pub fn named(response: Response, role: Role, name: &str) -> Response {
    response.widget_info(|| WidgetInfo::labeled(role, response.enabled(), name));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn tabs<T: Copy + PartialEq>(ui: &mut Ui, look: &Look, area: Rect, current: &mut T, items: &[(T, &str)]) {
    const HEIGHT: f32 = 36.0;
    let galleys: Vec<_> =
        items.iter().map(|(_, label)| ui.painter().layout_no_wrap((*label).to_owned(), strong(14.5), Color32::PLACEHOLDER)).collect();
    let width: f32 = galleys.iter().map(|galley| galley.size().x + 34.0).sum();
    let track = Rect::from_min_size(pos2(area.left(), area.center().y - HEIGHT / 2.0 - 4.0), vec2(width + 8.0, HEIGHT + 8.0));
    ui.painter().rect_filled(track, CornerRadius::same(22), Color32::from_white_alpha(84));
    let mut left = track.left() + 4.0;
    for ((value, label), galley) in items.iter().zip(galleys) {
        let selected = current == value;
        let rect = Rect::from_min_size(pos2(left, track.top() + 4.0), vec2(galley.size().x + 34.0, HEIGHT));
        left = rect.right();
        let response = ui.interact(rect, ui.scope_id().with(label), Sense::click());
        let on = ui.ctx().animate_bool_with_time(response.id, selected, 0.14);
        let hover = ui.ctx().animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
        ui.painter().rect_filled(rect, CornerRadius::same(18), look.ink.gamma_multiply(on.max(0.10 * hover)));
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, look.ink.lerp_to_gamma(look.case[0], on));
        focus_ring(ui, &response, rect, 18.0, look.ink);
        response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, label));
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            *current = *value;
        }
    }
}

pub fn toggle(ui: &mut Ui, look: &Look, on: &mut bool, name: &str) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(52.0, 30.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.14);
    ui.painter().rect_filled(rect, CornerRadius::same(15), LIGHT.gamma_multiply(0.18).lerp_to_gamma(look.case[0], t));
    let knob = pos2(rect.left() + 15.0 + 22.0 * t, rect.center().y);
    ui.painter().circle_filled(knob, 11.0, LIGHT.lerp_to_gamma(look.screen, t));
    focus_ring(ui, &response, rect, 15.0, LIGHT);
    response.widget_info(|| WidgetInfo::selected(Role::Switch, true, *on, name));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Телефон: экран светится, пока он на связи.
pub fn paint_phone(painter: &Painter, look: &Look, rect: Rect, lit: f32, glow: Color32) {
    if lit > 0.0 {
        let halo = RectShape::filled(rect.expand(2.0), CornerRadius::same(12), glow.gamma_multiply(0.62 * lit));
        painter.add(halo.with_blur_width(16.0));
    }
    painter.rect_filled(rect, CornerRadius::same(10), look.ink);
    let glass = rect.shrink(3.5);
    let dark = look.ink.lerp_to_gamma(look.case[1], 0.22);
    look::gradient(painter, glass, 7.0, [dark.lerp_to_gamma(look.lines[2], lit), dark.lerp_to_gamma(look.case[0], lit)]);
    let speaker = Rect::from_center_size(pos2(rect.center().x, glass.top() + 4.5), vec2(rect.width() * 0.26, 2.5));
    painter.rect_filled(speaker, CornerRadius::same(1), look.ink);
}

/// Однострочный текст, который сокращается многоточием и показывается целиком при наведении.
pub fn line(ui: &mut Ui, rect: Rect, value: impl Into<WidgetText>) -> Response {
    within(ui, rect, Layout::left_to_right(Align::Center), |ui| ui.add(Label::new(value).truncate().selectable(false)))
}

pub fn big_number(ui: &Ui, at: Pos2, value: &str, size: f32, color: Color32) -> Rect {
    ui.painter().text(at, Align2::LEFT_TOP, value, display(size), color)
}

pub fn hint(ui: &mut Ui, value: &str, color: Color32) {
    ui.add(Label::new(text(value, body(14.0), color)).wrap().selectable(false));
}

fn highlight(ui: &Ui, response: &Response, color: Color32) -> Color32 {
    let t = ui.ctx().animate_bool_with_time(response.id.with("hover"), response.hovered(), 0.12);
    color.lerp_to_gamma(Color32::WHITE, 0.16 * t)
}

/// Нажатая клавиша чуть утапливается.
fn press(ui: &Ui, response: &Response, rect: Rect) -> Rect {
    let t = ui.ctx().animate_bool_with_time(response.id.with("press"), response.is_pointer_button_down_on(), 0.06);
    Rect::from_center_size(rect.center(), rect.size() * (1.0 - 0.035 * t))
}

pub fn focus_ring(ui: &Ui, response: &Response, rect: Rect, radius: f32, color: Color32) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand(3.0), CornerRadius::same(radius as u8 + 3), Stroke::new(2.0, color), StrokeKind::Inside);
    }
}

pub fn size_of(ui: &Ui, value: &str, font: eframe::egui::FontId) -> Vec2 {
    ui.painter().layout_no_wrap(value.to_owned(), font, Color32::PLACEHOLDER).size()
}
