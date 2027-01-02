//! Снимки для docs/screenshots с выдуманными телефонами и показателями, без сервера и настоящих настроек.
//! Собирается только с `--features demo`: `PCRemote.exe <папка>` снимает все экраны и закрывается.

use crate::{
    Core, Server,
    monitor::{Memory, Metrics, Sample},
    net::Adapter,
    settings::Device,
    tray,
};
use eframe::egui::{self, ScreenshotCallback, ViewportCommand, ViewportId};
use std::{
    collections::VecDeque,
    env,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

const STEP: f64 = 1.5;

/// Имя снимка, экран и цвет корпуса.
pub const SCENES: [(&str, Scene, &str); 12] = [
    ("windows-home", Scene::Home, "mint"),
    ("windows-phones", Scene::Pairing, "mint"),
    ("windows-widget", Scene::Widget, "mint"),
    ("windows-settings", Scene::Settings, "lavender"),
    ("windows-relay", Scene::Relay, "lavender"),
    ("color-sky", Scene::Home, "sky"),
    ("color-lavender", Scene::Home, "lavender"),
    ("color-rose", Scene::Home, "rose"),
    ("color-amber", Scene::Home, "amber"),
    ("color-silver", Scene::Home, "silver"),
    ("windows-empty", Scene::Empty, "mint"),
    ("windows-small", Scene::Small, "mint"),
];

#[derive(Clone, Copy, PartialEq)]
pub enum Scene {
    Home,
    Pairing,
    Settings,
    /// Настройки с подключённым доступом через интернет.
    Relay,
    Widget,
    Empty,
    /// Наименьший размер окна, две видеокарты и длинные имена.
    Small,
}

pub fn run() {
    let core = Arc::new(core());
    let _tray = tray::Tray::new(core.clone());
    crate::ui::run(&core, true).expect("демо");
}

pub fn phone(name: &str) -> Device {
    let now = crate::clock::now_iso();
    Device { id: name.into(), name: name.into(), token_hash: "0".repeat(64), created_utc: now.clone(), last_seen_utc: Some(now) }
}

/// Адрес из диапазона для документации вместо настоящего.
pub fn adapter() -> Adapter {
    Adapter { index: 1, id: "{DEMO}".into(), name: "Ethernet".into(), addresses: vec![([192, 0, 2, 42].into(), 24)], home: true }
}

fn core() -> Core {
    let core = Core::open(env::temp_dir().join("PCRemoteDemo").join(crate::identity::random_hex()).join("settings.dat")).expect("демо");
    core.store
        .update(|s| {
            s.computer_name = "GAMING-PC".into();
            s.devices = vec![phone("Pixel 9"), Device { last_seen_utc: Some("2026-12-19T18:25:00+00:00".into()), ..phone("Galaxy S24") }];
            s.show_desktop_widget = true;
        })
        .expect("демо");
    core.online.lock().insert("Pixel 9".into(), 1);
    core.set_server(Server::Running);
    core
}

pub fn history() -> VecDeque<(Instant, Arc<Sample>)> {
    let now = Instant::now();
    let wave = |t: f64, base: f64, swing: f64, speed: f64| {
        (base + swing * ((t * speed).sin() * 0.6 + (t * speed * 2.3 + 1.0).sin() * 0.3 + (t * speed * 5.1).cos() * 0.22)).clamp(1.0, 100.0)
    };
    (0..34)
        .map(|i| {
            let t = f64::from(i) * 2.0;
            let used = (wave(t, 41.0, 3.0, 0.05) / 100.0 * 34_359_738_368.0) as u64;
            let sample = Sample {
                sampled_at: crate::clock::now_iso(),
                cpu: Metrics {
                    id: "cpu".into(),
                    name: "AMD Ryzen 7 7700 8-Core Processor".into(),
                    load: Some(wave(t, 34.0, 24.0, 0.16)),
                    temperature: None,
                },
                gpus: vec![Metrics {
                    id: "gpu".into(),
                    name: "AMD Radeon RX 6600".into(),
                    load: Some(wave(t + 7.0, 58.0, 30.0, 0.11)),
                    temperature: Some(61.0),
                }],
                memory: Some(Memory { total: 34_359_738_368, available: 34_359_738_368 - used, used, usage: used as f64 / 343_597_383.68 }),
                uptime_seconds: 24_120,
            };
            (now - Duration::from_secs_f64(66.0 - t), Arc::new(sample))
        })
        .collect()
}

/// Сцена для текущего момента; в её последней трети делается снимок.
pub fn scene(context: &egui::Context, taken: &mut usize) -> Option<(Scene, &'static str)> {
    let folder = env::args().nth(1)?;
    let time = context.input(|i| i.time);
    let (index, phase) = ((time / STEP) as usize, time % STEP);
    let Some((name, scene, accent)) = SCENES.get(index) else {
        tray::quit();
        return None;
    };
    if phase > STEP * 0.8 && *taken == index {
        *taken += 1;
        let file: PathBuf = Path::new(&folder).join(format!("{name}.png"));
        let target = if *scene == Scene::Widget { crate::ui::widget_id() } else { ViewportId::ROOT };
        let save = ScreenshotCallback::new(move |image| {
            let mut encoder = png::Encoder::new(std::fs::File::create(&file).expect("демо"), image.width() as u32, image.height() as u32);
            encoder.set_color(png::ColorType::Rgba);
            let pixels: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
            encoder.write_header().and_then(|mut w| w.write_image_data(&pixels)).expect("демо");
        });
        context.send_viewport_cmd_to(target, ViewportCommand::Screenshot(save));
    }
    context.request_repaint();
    Some((*scene, accent))
}
