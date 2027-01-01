//! Главная: имя компьютера, телефоны в доке и экран с живыми показателями.

use super::{
    App, Page, SAMPLE_INTERVAL, SPAN, Shared,
    controls::{Style, big_number, button, hint, line, named, paint_icon, paint_phone, size_of},
    look::{self, LIGHT, body, display, icon, strong, text},
    within,
};
use crate::{
    Server, clock,
    monitor::{Memory, Metrics, Sample},
};
use eframe::egui::{self, Align, CornerRadius, Layout, Pos2, Rect, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use std::time::{Duration, Instant};

const HEADER: f32 = 116.0;
const SLOT: egui::Vec2 = vec2(78.0, 96.0);
const READOUT: f32 = 262.0;

/// Строка экрана: число слева, осциллограмма справа.
pub struct Channel {
    pub title: String,
    pub name: String,
    pub value: Option<f64>,
    pub label: String,
    pub side: Option<String>,
    pub segments: Vec<Vec<Pos2>>,
}

impl App {
    pub(super) fn home(&mut self, ui: &mut Ui, area: Rect) {
        let (header, rest) = area.split_top_bottom_at_y(area.top() + HEADER);
        let dock = self.dock(ui, header);
        self.title(ui, header.with_max_x(dock.left() - 24.0));

        let screen = rest.with_min_y(rest.top() + 14.0);
        self.look.paint_screen(ui.painter(), screen, 30.0);
        // Графики уходят за правый край экрана, числа держатся левого.
        let inner = Rect::from_min_max(screen.min + vec2(30.0, 16.0), screen.max - vec2(1.0, 16.0));
        let channels = channels(&self.shared);
        let height = inner.height() / channels.len() as f32;
        for (i, channel) in channels.iter().enumerate() {
            let row = Rect::from_min_size(inner.min + vec2(0.0, height * i as f32), vec2(inner.width(), height));
            self.channel(ui, row, channel, self.look.lines[line_color(i, channels.len())]);
        }
        // График плывёт непрерывно, но только пока на окно смотрят. За минуту он проходит ширину окна,
        // поэтому на пятнадцати кадрах в секунду сдвигается меньше чем на пиксель.
        if ui.input(|i| i.focused) {
            ui.ctx().request_repaint_after(Duration::from_millis(66));
        }
    }

    fn title(&self, ui: &mut Ui, area: Rect) {
        let name = self.core().store.get().computer_name.clone();
        line(ui, Rect::from_min_size(area.min + vec2(0.0, 8.0), vec2(area.width(), 48.0)), text(name, display(35.0), self.look.ink));
        let below = Rect::from_min_max(pos2(area.left(), area.top() + 60.0), area.max);
        within(ui, below, Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(egui::Label::new(text(self.status(), strong(15.5), self.look.ink)).wrap().selectable(false));
            if let (Server::Running, Some((_, sample))) = (self.core().server(), self.shared.history.lock().back()) {
                hint(ui, &format!("Компьютер включён {}", duration(sample.uptime_seconds)), self.look.ink.gamma_multiply(0.74));
            }
        });
    }

    /// Одна фраза о самом важном: работает ли сервер и на связи ли телефон.
    fn status(&self) -> String {
        match self.core().server() {
            Server::Starting => return "Запускаем сервер".into(),
            Server::Failed(reason) => return reason,
            Server::Running => {}
        }
        let (settings, online) = (self.core().store.get(), self.core().online.lock());
        let names: Vec<&str> = settings.devices.iter().filter(|d| online.contains_key(&d.id)).map(|d| d.name.as_str()).collect();
        match (&names[..], settings.devices.iter().max_by_key(|d| &d.last_seen_utc)) {
            ([name], _) => format!("{name} на связи"),
            ([_, ..], _) => format!("На связи {}", names.join(", ")),
            ([], None) => "Готов к работе. Добавьте телефон, чтобы управлять компьютером с него".into(),
            ([], Some(last)) => match last.last_seen_utc.as_deref().and_then(clock::describe) {
                Some(time) => format!("Ждём телефон. {} подключался {time}", last.name),
                None => format!("Ждём {}. Откройте на нём PC Remote", last.name),
            },
        }
    }

    /// Док с телефонами справа; возвращает занятое место.
    fn dock(&mut self, ui: &mut Ui, area: Rect) -> Rect {
        let mut phones = self.core().store.get().devices.clone();
        if phones.is_empty() {
            let width = size_of(ui, "Добавить телефон", strong(14.5)).x + 64.0;
            let place = Rect::from_min_size(pos2(area.right() - width, area.top() + 14.0), vec2(width, 40.0));
            within(ui, place, Layout::right_to_left(Align::Center), |ui| {
                if button(ui, &self.look, Style::Ink, icon::PLUS, "Добавить телефон").clicked() {
                    self.add_phone();
                }
            });
            return place;
        }
        // Сначала те, что на связи, затем недавние.
        let online = self.core().online.lock().clone();
        phones.sort_by_key(|d| std::cmp::Reverse((online.contains_key(&d.id), d.last_seen_utc.clone())));
        phones.truncate(3);
        let place = Rect::from_min_max(pos2(area.right() - SLOT.x * (phones.len() + 1) as f32, area.top() + 6.0), area.max);
        for (i, phone) in phones.iter().enumerate() {
            let slot = Rect::from_min_size(place.min + vec2(SLOT.x * i as f32, 0.0), SLOT);
            let connected = online.contains_key(&phone.id);
            let response = ui.interact(slot, ui.scope_id().with(&phone.id), Sense::click());
            let lit = ui.ctx().animate_bool_with_time(response.id, connected, 0.35);
            let lift = ui.ctx().animate_bool_with_time(response.id.with("lift"), response.hovered() || response.has_focus(), 0.12);
            paint_phone(ui.painter(), &self.look, body_of(slot).translate(vec2(0.0, -3.0 * lift)), lit, egui::Color32::WHITE);
            self.caption(ui, slot, &phone.name);
            let state = if connected { "на связи" } else { "не на связи" };
            if named(response, Role::Button, &format!("{}, {state}", phone.name)).clicked() {
                self.page = Page::Phones;
            }
        }
        let slot = Rect::from_min_size(place.min + vec2(SLOT.x * phones.len() as f32, 0.0), SLOT);
        let response = ui.interact(slot, ui.scope_id().with("добавить"), Sense::click());
        let t = ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), 0.12);
        ui.painter().rect_filled(body_of(slot), CornerRadius::same(10), self.look.ink.gamma_multiply(0.08 + 0.10 * t));
        ui.painter().rect_stroke(body_of(slot), CornerRadius::same(10), Stroke::new(1.5, self.look.ink.gamma_multiply(0.55)), StrokeKind::Inside);
        paint_icon(ui.painter(), body_of(slot).center(), icon::PLUS, 18.0, self.look.ink);
        self.caption(ui, slot, "Добавить");
        if named(response, Role::Button, "Добавить телефон").clicked() {
            self.add_phone();
        }
        place
    }

    fn caption(&self, ui: &mut Ui, slot: Rect, name: &str) {
        let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), strong(12.0), self.look.ink);
        job.wrap = egui::text::TextWrapping::truncate_at_width(slot.width() - 6.0);
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(pos2(slot.center().x - galley.size().x / 2.0, slot.bottom() - 18.0), galley, self.look.ink);
    }

    /// Плавно ведёт число к новому значению в ритме графика. Стандартная анимация egui просила бы кадры без остановки.
    fn roll(&mut self, ui: &Ui, channel: &str, target: f32) -> f32 {
        let (focused, dt) = ui.input(|i| (i.focused, i.stable_dt));
        let shown = self.numbers.entry(channel.to_owned()).or_insert(target);
        *shown += (target - *shown) * if focused { 1.0 - (-9.0 * dt).exp() } else { 1.0 };
        *shown
    }

    fn channel(&mut self, ui: &mut Ui, row: Rect, channel: &Channel, color: egui::Color32) {
        let graph = Rect::from_min_max(pos2(row.left() + READOUT + 18.0, row.top() + 12.0), pos2(row.right(), row.bottom() - 10.0));
        let baseline = Stroke::new(1.0, LIGHT.gamma_multiply(0.10));
        ui.painter().hline(graph.x_range(), graph.bottom(), baseline);
        look::oscillogram(ui.painter(), graph, &channel.segments, color);

        // В маленьком окне с несколькими видеокартами строки ниже, поэтому число мельче.
        let (size, title, name, block) = if row.height() < 108.0 { (27.0, 34.0, 53.0, 74.0) } else { (38.0, 49.0, 70.0, 92.0) };
        let top = row.top() + ((row.height() - block) / 2.0).max(0.0);
        let id = ui.scope_id().with((&channel.title, "число"));
        let shown = channel.value.map(|value| self.roll(ui, &channel.title, value as f32));
        let number = shown.map_or("–".into(), |value| channel.label.replace("{}", &format!("{value:.0}")));
        let number = big_number(ui, pos2(row.left(), top), &number, size, color);
        if let Some(side) = &channel.side {
            let at = number.right_bottom() + vec2(12.0, -size * 0.24);
            ui.painter().text(at, egui::Align2::LEFT_BOTTOM, side, strong(17.0), LIGHT.gamma_multiply(0.82));
        }
        let place = |y: f32, height: f32| Rect::from_min_size(pos2(row.left(), top + y), vec2(READOUT, height));
        line(ui, place(title, 22.0), text(&channel.title, strong(15.5), LIGHT));
        line(ui, place(name, 20.0), text(&channel.name, body(13.5), LIGHT.gamma_multiply(0.66)));

        let response = ui.interact(graph, id.with("график"), Sense::hover());
        let value = channel.value.map_or("нет данных".into(), |value| format!("сейчас {value:.0}%"));
        response.widget_info(|| WidgetInfo::labeled(Role::Meter, true, format!("{}, загрузка за минуту, {value}", channel.title)));
    }
}

fn body_of(slot: Rect) -> Rect {
    Rect::from_center_size(pos2(slot.center().x, slot.top() + 38.0), vec2(40.0, 66.0))
}

/// Процессор всегда первого цвета, память третьего, видеокарты между ними делят второй.
pub fn line_color(index: usize, count: usize) -> usize {
    match index {
        0 => 0,
        i if i + 1 == count => 2,
        _ => 1,
    }
}

pub fn channels(shared: &Shared) -> Vec<Channel> {
    let history = shared.history.lock();
    let latest = history.back().map(|(_, sample)| sample.clone());
    // Правый край отстаёт на один снимок: тогда кривая всегда уходит за край и не обрывается.
    let now = Instant::now() - SAMPLE_INTERVAL;
    // В первую минуту шкала короче, чтобы кривая сразу занимала экран, а не ползла от края.
    let span = history.front().map_or(SPAN, |(first, _)| first.elapsed().clamp(4 * SAMPLE_INTERVAL, SPAN));
    let device = |title: String, metrics: Option<&Metrics>, select: &dyn Fn(&Sample) -> Option<f64>| Channel {
        title,
        name: metrics.map_or("Нет данных".into(), |m| m.name.clone()),
        value: metrics.and_then(|m| m.load),
        label: "{}%".into(),
        side: metrics.and_then(|m| m.temperature).map(|t| format!("{t:.0} °C")),
        segments: segments(&*history, now, span, select),
    };

    let mut channels = vec![device("Процессор".into(), latest.as_ref().map(|s| &s.cpu), &|s| s.cpu.load)];
    let gpus = latest.as_ref().map(|s| s.gpus.as_slice()).unwrap_or_default();
    for (i, gpu) in gpus.iter().enumerate() {
        let title = if gpus.len() > 1 { format!("Видеокарта {}", i + 1) } else { "Видеокарта".into() };
        channels.push(device(title, Some(gpu), &|s| s.gpus.iter().find(|g| g.id == gpu.id).and_then(|g| g.load)));
    }
    let memory = latest.as_ref().and_then(|s| s.memory.as_ref());
    channels.push(Channel {
        title: "Память".into(),
        name: memory.map_or("Нет данных".into(), |Memory { total, used, .. }| format!("{} из {} ГБ", gigabytes(*used), gigabytes(*total))),
        value: memory.map(|m| m.usage),
        label: "{}%".into(),
        side: None,
        segments: segments(&*history, now, span, &|s| s.memory.as_ref().map(|m| m.usage)),
    });
    channels
}

fn segments<'a>(
    history: impl IntoIterator<Item = &'a (Instant, std::sync::Arc<Sample>)>,
    now: Instant,
    span: Duration,
    select: &dyn Fn(&Sample) -> Option<f64>,
) -> Vec<Vec<Pos2>> {
    let mut segments: Vec<Vec<Pos2>> = vec![Vec::new()];
    let mut previous: Option<Instant> = None;
    for (at, sample) in history {
        let gap = previous.is_some_and(|previous| *at - previous > 3 * SAMPLE_INTERVAL);
        previous = Some(*at);
        let value = select(sample);
        if gap || value.is_none() {
            segments.push(Vec::new());
        }
        if let (Some(value), Some(segment)) = (value, segments.last_mut()) {
            let age = now.checked_duration_since(*at).map_or_else(|| -(*at - now).as_secs_f32(), |age| age.as_secs_f32());
            segment.push(pos2(1.0 - age / span.as_secs_f32(), (value / 100.0) as f32));
        }
    }
    segments
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / f64::from(1 << 30)).replace('.', ",").trim_end_matches(",0").to_owned()
}

pub fn duration(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
    match days {
        0 => format!("{hours} ч {minutes} мин"),
        _ => format!("{days} дн {hours} ч"),
    }
}
