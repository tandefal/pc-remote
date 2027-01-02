//! PC Remote для Windows: сервер для телефона, значок в трее и окно. Всё в одном процессе.
//! Окно создаётся только на время показа, поэтому в трее остаются лишь сервер и значок.

#![cfg_attr(not(test), windows_subsystem = "windows")]
#![cfg_attr(feature = "demo", allow(dead_code))]

mod apps;
mod clock;
mod commands;
#[cfg(feature = "demo")]
mod demo;
mod identity;
mod input;
mod monitor;
mod net;
mod pairing;
mod processes;
mod relay;
mod screen;
mod server;
mod settings;
mod tray;
mod ui;
mod update;

use parking_lot::Mutex;
use std::{collections::HashMap, env, path::PathBuf, sync::Arc, thread};
use tokio::{sync::Notify, task::AbortHandle};
use tray::Request;

/// Общее состояние сервера и окна.
pub struct Core {
    pub store: settings::Store,
    pub identity: identity::Identity,
    pub pairing: pairing::Pairing,
    pub monitor: monitor::Monitor,
    pub apps: apps::Apps,
    pub processes: processes::Processes,
    pub commands: commands::Commands,
    pub limiter: server::Limiter,
    /// Открытые потоки состояния по идентификатору телефона.
    pub online: Mutex<HashMap<String, usize>>,
    /// Сеансы экрана по идентификатору телефона, в том числе уже закончившиеся.
    pub screens: Mutex<HashMap<String, AbortHandle>>,
    /// Сообщает, что адрес посредника в настройках сменился.
    pub relay_changed: Notify,
    link: Mutex<relay::Link>,
    server: Mutex<Server>,
    advertisement: Mutex<Option<net::Advertisement>>,
    /// Контекст открытого окна, чтобы перерисовать его при событиях сервера.
    window: Mutex<Option<eframe::egui::Context>>,
}

#[derive(Clone, PartialEq)]
pub enum Server {
    Starting,
    Running,
    Failed(String),
}

impl Core {
    fn open(settings: PathBuf) -> Result<Self, String> {
        let store = settings::Store::open(settings)?;
        let identity = identity::Identity::load(&store)?;
        Ok(Self {
            store,
            identity,
            pairing: Default::default(),
            monitor: Default::default(),
            apps: Default::default(),
            processes: Default::default(),
            commands: Default::default(),
            limiter: Default::default(),
            online: Default::default(),
            screens: Default::default(),
            relay_changed: Default::default(),
            link: Default::default(),
            server: Mutex::new(Server::Starting),
            advertisement: Default::default(),
            window: Default::default(),
        })
    }

    pub fn server(&self) -> Server {
        self.server.lock().clone()
    }

    pub fn is_running(&self) -> bool {
        self.server() == Server::Running
    }

    fn set_server(&self, state: Server) {
        *self.server.lock() = state;
        self.notify();
    }

    /// Связь с посредником для доступа через интернет.
    pub fn link(&self) -> relay::Link {
        self.link.lock().clone()
    }

    fn set_link(&self, link: relay::Link) {
        *self.link.lock() = link;
        self.notify();
    }

    fn set_window(&self, window: Option<eframe::egui::Context>) {
        *self.window.lock() = window;
    }

    /// Просит открытое окно перерисоваться.
    pub fn notify(&self) {
        if let Some(window) = &*self.window.lock() {
            window.request_repaint();
        }
    }

    /// Объявляет компьютер в сети заново, если сменились сеть, имя или порт.
    pub fn advertise(&self) {
        let (id, name, port) = {
            let settings = self.store.get();
            (settings.computer_id.clone(), settings.computer_name.clone(), settings.port)
        };
        net::Advertisement::refresh(&mut self.advertisement.lock(), &id, &name, port, &self.identity.fingerprint);
    }
}

fn main() {
    #[cfg(feature = "demo")]
    demo::run();
    #[cfg(not(feature = "demo"))]
    start();
}

fn start() {
    update::wait_for_previous();
    let Some(_instance) = tray::claim_instance() else { return };
    let folder = env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default().join("PCRemote");
    let core = match Core::open(folder.join("settings.dat")) {
        Ok(core) => Arc::new(core),
        Err(message) => return tray::alert(&message),
    };
    update::remove_previous();

    let server = core.clone();
    thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("не удалось запустить сервер");
        runtime.block_on(server::run(server));
    });

    let tray = tray::Tray::new(core.clone());
    let mut open = !env::args().any(|argument| argument == "--background");
    loop {
        if (open || core.store.get().show_desktop_widget)
            && let Err(error) = ui::run(&core, open)
        {
            tray::alert(&format!("Не удалось открыть окно. Сервер продолжает работать, телефон можно подключать.\n\n{error}"));
        }
        match tray.wait() {
            Request::Open => open = true,
            Request::Quit => break,
        }
    }
    core.advertisement.lock().take();
    let _ = core.store.flush();
}
