//! Одноразовое сопряжение: QR-код с секретом на три минуты, ограничение попыток, выдача токена телефону.

use crate::{Core, clock, identity, net::Adapter, settings::Device};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::VecDeque,
    io,
    time::{Duration, Instant},
};

pub const LIFETIME: Duration = Duration::from_secs(180);

#[derive(Default)]
pub struct Pairing {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    session: Option<Session>,
    attempts: VecDeque<Instant>,
    /// Имя телефона, который только что прошёл сопряжение, для экрана «Готово».
    paired: Option<String>,
}

struct Session {
    secret: String,
    interface: String,
    started: Instant,
}

impl Session {
    fn is_active(&self) -> bool {
        self.started.elapsed() < LIFETIME
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairRequest {
    #[serde(default)]
    secret: String,
    #[serde(default)]
    device_name: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairResponse {
    computer_id: String,
    computer_name: String,
    device_id: String,
    token: String,
    certificate_sha256: String,
}

impl Pairing {
    /// Содержимое нового QR-кода. Прежний код сразу перестаёт действовать.
    pub fn start(&self, core: &Core, adapter: &Adapter) -> String {
        let secret = identity::secret::<32>();
        let payload = {
            let settings = core.store.get();
            json!({
                "v": 1, "id": settings.computer_id, "name": settings.computer_name, "port": settings.port,
                "secret": secret, "cert": core.identity.fingerprint, "hosts": adapter.hosts(),
            })
        };
        let mut state = self.state.lock();
        state.session = Some(Session { secret, interface: adapter.id.clone(), started: Instant::now() });
        state.paired = None;
        payload.to_string()
    }

    pub fn cancel(&self) {
        let mut state = self.state.lock();
        state.session = None;
        state.paired = None;
    }

    /// Сколько ещё действует код; `None`, если кода нет или он истёк.
    pub fn remaining(&self) -> Option<Duration> {
        self.state.lock().session.as_ref().and_then(|s| LIFETIME.checked_sub(s.started.elapsed()))
    }

    pub fn paired(&self) -> Option<String> {
        self.state.lock().paired.clone()
    }

    /// Сеть вне частных диапазонов открыта, пока действует её QR-код, и после успешного сопряжения через неё.
    pub fn is_interface_allowed(&self, core: &Core, id: &str) -> bool {
        self.state.lock().session.as_ref().is_some_and(|s| s.is_active() && s.interface == id)
            || core.store.get().paired_interface_ids.iter().any(|paired| paired == id)
    }

    /// `Ok(None)`: код неверный, истёк или попыток слишком много.
    pub fn complete(&self, core: &Core, request: PairRequest) -> io::Result<Option<PairResponse>> {
        let mut state = self.state.lock();
        while state.attempts.front().is_some_and(|at| at.elapsed() > Duration::from_secs(60)) {
            state.attempts.pop_front();
        }
        if state.attempts.len() >= 8 {
            return Ok(None);
        }
        state.attempts.push_back(Instant::now());
        // Хэши вместо самих строк: время сравнения не выдаёт, сколько символов секрета угадано.
        let hash = |secret: &str| identity::sha256_hex(secret.as_bytes());
        let matches = |s: &mut Session| s.is_active() && hash(&s.secret) == hash(&request.secret);
        let Some(session) = state.session.take_if(matches) else {
            return Ok(None);
        };

        let token = identity::secret::<48>();
        let name: String = request.device_name.unwrap_or_default().trim().chars().take(80).collect();
        let device = Device {
            id: identity::random_hex(),
            name: if name.is_empty() { "Android".into() } else { name },
            token_hash: token_hash(&token),
            created_utc: clock::now_iso(),
            last_seen_utc: None,
        };
        let response = core.store.update(|settings| {
            settings.devices.push(device.clone());
            if !settings.paired_interface_ids.contains(&session.interface) {
                settings.paired_interface_ids.push(session.interface.clone());
            }
            PairResponse {
                computer_id: settings.computer_id.clone(),
                computer_name: settings.computer_name.clone(),
                device_id: device.id.clone(),
                token,
                certificate_sha256: core.identity.fingerprint.clone(),
            }
        })?;
        state.paired = Some(device.name);
        Ok(Some(response))
    }
}

/// На диске лежит только хэш токена, в верхнем регистре, как его писали версии 1.0.x.
pub fn token_hash(token: &str) -> String {
    identity::sha256_hex(token.as_bytes()).to_uppercase()
}
