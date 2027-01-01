//! Виджет на рабочем столе: маленький полупрозрачный экран в цветной рамке. Работает и без главного окна.

use super::{
    SAMPLE_INTERVAL, Shared,
    controls::{line, named, paint_icon},
    home::{self, line_color},
    look::{self, LIGHT, body, display, icon, strong, text},
};
use eframe::egui::{
    Align2, Context, CornerRadius, Pos2, Rect, Role, Sense, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId, WindowLevel, pos2, vec2,
};
use std::sync::Arc;
use windows::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint},
    UI::WindowsAndMessaging::{SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW},
};

const WIDTH: f32 = 290.0;
const HEADER: f32 = 46.0;
const ROW: f32 = 54.0;
const FOOTER: f32 = 12.0;

pub fn id() -> ViewportId {
    ViewportId::from_hash_of("widget")
}

pub fn show(context: &Context, shared: &Arc<Shared>) {
    let rows = shared.history.lock().back().map_or(3, |(_, sample)| sample.gpus.len() + 2);
    let size = vec2(WIDTH, HEADER + ROW * rows as f32 + FOOTER);
    let topmost = shared.core.store.get().desktop_widget_topmost;
    // Место выбирается один раз при открытии, дальше окно двигает пользователь.
    let place = *shared.widget_place.lock().get_or_insert_with(|| place(shared, size, context.pixels_per_point()));
    let builder = ViewportBuilder::default()
        .with_title("PC Remote: виджет")
        .with_decorations(false)
        .with_transparent(true)
        .with_has_shadow(false)
        .with_resizable(false)
        .with_taskbar(false)
        .with_active(false)
        .with_position(place)
        .with_inner_size(size)
        .with_window_level(level(topmost));
    let shared = shared.clone();
    context.show_viewport_deferred(id(), builder, move |ui, _| draw(ui, &shared));
}

fn level(topmost: bool) -> WindowLevel {
    if topmost { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal }
}

/// Прошлое место, если оно всё ещё на каком-то из мониторов, иначе правый нижний угол.
fn place(shared: &Shared, size: Vec2, scale: f32) -> Pos2 {
    let settings = shared.core.store.get();
    if let (Some(left), Some(top)) = (settings.desktop_widget_left, settings.desktop_widget_top) {
        let handle = POINT { x: ((left as f32 + 40.0) * scale) as i32, y: ((top as f32 + 20.0) * scale) as i32 };
        if !unsafe { MonitorFromPoint(handle, MONITOR_DEFAULTTONULL) }.is_invalid() {
            return pos2(left as f32, top as f32);
        }
    }
    let mut work = RECT::default();
    let _ = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut work).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    pos2(work.right as f32, work.bottom as f32) / scale - size - vec2(20.0, 20.0)
}

fn draw(ui: &mut Ui, shared: &Shared) {
    let look = *shared.look.lock();
    let window = ui.max_rect();
    let panel = window.shrink(2.0);
    ui.painter().rect_filled(panel, CornerRadius::same(24), look.screen.gamma_multiply(0.91));
    look::gradient_frame(ui.painter(), panel, 24.0, 3.0, look.case);

    if ui.interact(window, ui.scope_id().with("перенос"), Sense::drag()).drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    remember_place(ui, shared);

    let inner = panel.shrink2(vec2(18.0, 0.0));
    let (header, rows) = inner.split_top_bottom_at_y(panel.top() + HEADER);
    let name = shared.core.store.get().computer_name.clone();
    line(
        ui,
        Rect::from_min_max(pos2(header.left(), header.top() + 12.0), pos2(header.right() - 68.0, header.bottom())),
        text(name, strong(14.0), LIGHT),
    );
    let topmost = shared.core.store.get().desktop_widget_topmost;
    let (glyph, name) =
        if topmost { (icon::UNPIN, "Не держать поверх окон") } else { (icon::PIN, "Держать поверх окон") };
    if small_button(ui, pos2(header.right() - 46.0, header.center().y + 2.0), glyph, name) && save(shared, |s| s.desktop_widget_topmost = !topmost) {
        ui.ctx().send_viewport_cmd(ViewportCommand::WindowLevel(level(!topmost)));
    }
    let close = small_button(ui, pos2(header.right() - 12.0, header.center().y + 2.0), icon::CLOSE, "Убрать виджет");
    if (close || ui.input(|i| i.viewport().close_requested())) && save(shared, |s| s.show_desktop_widget = false) {
        shared.core.notify();
    }

    let channels = home::channels(shared);
    for (i, channel) in channels.iter().enumerate() {
        let row = Rect::from_min_size(rows.min + vec2(0.0, ROW * i as f32), vec2(rows.width(), ROW));
        let color = look.lines[line_color(i, channels.len())];
        // Кривая стоит между подписью и числом, чтобы не мешать их читать.
        let graph = Rect::from_min_max(row.min + vec2(90.0, 12.0), row.max - vec2(72.0, 12.0));
        look::oscillogram(ui.painter(), graph, &channel.segments, color);
        let number = channel.value.map_or("–".into(), |value| channel.label.replace("{}", &format!("{value:.0}")));
        ui.painter().text(row.right_center(), Align2::RIGHT_CENTER, number, display(19.0), color);
        line(ui, Rect::from_min_size(row.min + vec2(0.0, 9.0), vec2(150.0, 20.0)), text(&channel.title, strong(14.0), LIGHT));
        let side = channel.side.as_deref().unwrap_or(if i + 1 == channels.len() { &channel.name } else { "" });
        line(ui, Rect::from_min_size(row.min + vec2(0.0, 28.0), vec2(150.0, 18.0)), text(side, body(12.5), LIGHT.gamma_multiply(0.72)));
    }
    ui.ctx().request_repaint_after(SAMPLE_INTERVAL);
}

fn small_button(ui: &mut Ui, center: Pos2, glyph: &str, name: &str) -> bool {
    let response = ui.interact(Rect::from_center_size(center, vec2(30.0, 30.0)), ui.scope_id().with(name), Sense::click());
    let t = ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), 0.12);
    ui.painter().circle_filled(center, 14.0, LIGHT.gamma_multiply(0.14 * t));
    paint_icon(ui.painter(), center, glyph, 15.0, LIGHT.gamma_multiply(0.72 + 0.28 * t));
    named(response, Role::Button, name).on_hover_text(name).clicked()
}

fn remember_place(ui: &Ui, shared: &Shared) {
    let (place, moving) = ui.input(|i| (i.viewport().outer_rect.map(|r| r.min), i.pointer.any_down()));
    let Some(place) = place.filter(|_| !moving) else { return };
    let saved = {
        let settings = shared.core.store.get();
        (settings.desktop_widget_left, settings.desktop_widget_top)
    };
    let place = (Some(f64::from(place.x)), Some(f64::from(place.y)));
    if saved != place {
        save(shared, |s| (s.desktop_widget_left, s.desktop_widget_top) = place);
    }
}

fn save(shared: &Shared, change: impl FnOnce(&mut crate::settings::Settings)) -> bool {
    shared.core.store.update(change).is_ok()
}
