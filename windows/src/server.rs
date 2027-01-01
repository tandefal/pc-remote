//! HTTPS API для телефона. Контракт описан в docs/PROJECT_MAP.md и общий с Android-клиентом.

use crate::{
    Core, Server,
    commands::{self, Outcome},
    identity, net,
    pairing::{self, PairRequest},
    settings::{DEFAULT_PORT, Settings},
};
use http_body_util::{BodyExt, Full, Limited, combinators::BoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Body, Bytes, Frame, Incoming},
    header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::HashMap,
    convert::Infallible,
    io,
    net::{IpAddr, Ipv4Addr},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Semaphore, mpsc},
    task::spawn_blocking,
    time::{sleep, timeout},
};
use tokio_rustls::TlsAcceptor;

const MAX_BODY: usize = 16 * 1024;
const MAX_CONNECTIONS: usize = 64;
const REQUESTS_PER_MINUTE: u32 = 120;
const EVENT_INTERVAL: Duration = Duration::from_secs(2);

type Reply = Response<BoxBody<Bytes, Infallible>>;

/// Запускает сервер и не возвращается. Если порт занят, объясняет это в окне и пробует снова.
pub async fn run(core: Arc<Core>) {
    tokio::spawn(maintain(core.clone()));
    let listener = loop {
        if let Ok(listener) = bind(&core, Ipv4Addr::UNSPECIFIED).await {
            break listener;
        }
        let port = core.store.get().port;
        core.set_server(Server::Failed(format!(
            "Порт {port} занят Windows или другой программой, поэтому телефоны не подключатся. Если это не пройдёт само, \
             отвяжите телефоны и добавьте заново: PC Remote перейдёт на свободный порт."
        )));
        sleep(Duration::from_secs(5)).await;
    };
    core.set_server(Server::Running);
    core.advertise();
    serve(core, listener).await;
}

/// Раз в десять секунд обновляет запись mDNS, если сменилась сеть, раз в минуту записывает время подключений.
async fn maintain(core: Arc<Core>) {
    let mut saved = Instant::now();
    loop {
        sleep(Duration::from_secs(10)).await;
        if core.is_running() {
            core.advertise();
        }
        if saved.elapsed() > Duration::from_secs(60) {
            // Неудачная запись повторится через минуту.
            let _ = core.store.flush();
            saved = Instant::now();
        }
    }
}

/// Пока телефонов нет, порт можно сменить: новый попадёт в QR-код. С привязанными телефонами порт не меняется.
async fn bind(core: &Core, address: Ipv4Addr) -> io::Result<TcpListener> {
    let Settings { port, devices, .. } = core.store.get().clone();
    let saved = TcpListener::bind((address, port)).await;
    if saved.is_ok() || !devices.is_empty() {
        return saved;
    }
    for candidate in (DEFAULT_PORT..).take(20) {
        if let Ok(listener) = TcpListener::bind((address, candidate)).await {
            core.store.update(|settings| settings.port = candidate)?;
            return Ok(listener);
        }
    }
    saved
}

pub async fn serve(core: Arc<Core>, listener: TcpListener) {
    let tls = TlsAcceptor::from(core.identity.tls.clone());
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let Ok(slot) = slots.clone().acquire_owned().await else { return };
        let Ok((stream, _)) = listener.accept().await else {
            sleep(Duration::from_millis(100)).await;
            continue;
        };
        let (core, tls) = (core.clone(), tls.clone());
        tokio::spawn(async move {
            let _slot = slot;
            let _ = connection(core, tls, stream).await;
        });
    }
}

async fn connection(core: Arc<Core>, tls: TlsAcceptor, stream: TcpStream) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (IpAddr::V4(local), IpAddr::V4(remote)) = (stream.local_addr()?.ip(), stream.peer_addr()?.ip()) else { return Ok(()) };
    stream.set_nodelay(true)?;
    let stream = timeout(Duration::from_secs(10), tls.accept(stream)).await??;
    let service = service_fn(|request| {
        let core = core.clone();
        async move { Ok::<_, Infallible>(route(&core, local, remote, request).await.unwrap_or_else(Failure::into_reply)) }
    });
    http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(30))
        .max_buf_size(MAX_BODY)
        .serve_connection(TokioIo::new(stream), service)
        .await?;
    Ok(())
}

/// Ошибка, которую телефон показывает пользователю.
struct Failure(StatusCode, &'static str, &'static str);

const NOT_FOUND: Failure = Failure(StatusCode::NOT_FOUND, "not_found", "Неизвестный запрос.");
const UNAUTHORIZED: Failure = Failure(StatusCode::UNAUTHORIZED, "unauthorized", "Требуется действующая авторизация устройства.");
const INTERNAL: Failure = Failure(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Внутренняя ошибка сервера.");

impl Failure {
    fn into_reply(self) -> Reply {
        let Self(status, code, message) = self;
        json_reply(status, &json!({ "code": code, "message": message, "traceId": identity::random_hex() }))
    }
}

fn json_reply(status: StatusCode, value: &impl Serialize) -> Reply {
    let body = serde_json::to_vec(value).expect("ответ API всегда сериализуется");
    let mut reply = Response::new(Full::from(body).boxed());
    *reply.status_mut() = status;
    reply.headers_mut().insert(CONTENT_TYPE, "application/json; charset=utf-8".parse().expect("верный заголовок"));
    reply
}

async fn route(core: &Arc<Core>, local: Ipv4Addr, remote: Ipv4Addr, request: Request<Incoming>) -> Result<Reply, Failure> {
    if !net::is_allowed(local, remote, |id| core.pairing.is_interface_allowed(core, id)) {
        return Err(Failure(StatusCode::FORBIDDEN, "local_network_required", "Доступ разрешён только из локальной или выбранной сети."));
    }
    if !core.limiter.allow(remote) {
        return Err(Failure(StatusCode::TOO_MANY_REQUESTS, "rate_limited", "Слишком много запросов. Повторите позже."));
    }
    let path = request.uri().path().to_owned();
    let segments: Vec<&str> = path.strip_prefix("/api/v1/").ok_or(NOT_FOUND)?.split('/').collect();
    let (get, post) = (request.method() == Method::GET, request.method() == Method::POST);
    match segments[..] {
        ["health"] if get => {
            let settings = core.store.get();
            return Ok(json_reply(
                StatusCode::OK,
                &json!({
                    "status": "ok", "computerId": settings.computer_id, "computerName": settings.computer_name,
                    "version": env!("CARGO_PKG_VERSION"),
                }),
            ));
        }
        ["pair"] if post => return pair(core, request).await,
        _ => {}
    }

    let device = authorize(core, &request).ok_or(UNAUTHORIZED)?;
    core.store.touch(&device);
    match segments[..] {
        ["auth", "check"] if get => Ok(json_reply(StatusCode::OK, &json!({ "authorized": true, "computerName": core.store.get().computer_name }))),
        ["apps"] if get => {
            let core = core.clone();
            let apps = spawn_blocking(move || core.apps.list()).await.map_err(|_| INTERNAL)?;
            Ok(json_reply(StatusCode::OK, &apps))
        }
        ["events"] if get => Ok(events(core.clone(), device)),
        ["commands", "lock"] if post => command(core, device, &request, |_| commands::lock()).await,
        ["commands", "reboot"] if post => command(core, device, &request, |_| commands::reboot()).await,
        ["commands", "shutdown"] if post => command(core, device, &request, |_| commands::shutdown()).await,
        ["apps", "terminate-all"] if post => command(core, device, &request, |core| core.apps.terminate_all()).await,
        ["apps", id, "exit"] if post => {
            let id = id.to_owned();
            command(core, device, &request, move |core| core.apps.exit(&id)).await
        }
        ["apps", id, "terminate"] if post => {
            let id = id.to_owned();
            command(core, device, &request, move |core| core.apps.terminate(&id)).await
        }
        _ => Err(NOT_FOUND),
    }
}

/// Идентификатор устройства, которому принадлежит токен.
fn authorize(core: &Core, request: &Request<Incoming>) -> Option<String> {
    let (scheme, token) = request.headers().get(AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    let hash = scheme.eq_ignore_ascii_case("bearer").then(|| pairing::token_hash(token))?;
    core.store.get().devices.iter().find(|d| d.token_hash.eq_ignore_ascii_case(&hash)).map(|d| d.id.clone())
}

async fn pair(core: &Arc<Core>, request: Request<Incoming>) -> Result<Reply, Failure> {
    const TOO_LARGE: Failure = Failure(StatusCode::PAYLOAD_TOO_LARGE, "invalid_request", "Слишком большой запрос.");
    const INVALID: Failure = Failure(StatusCode::BAD_REQUEST, "invalid_request", "Некорректный запрос.");
    if request.body().size_hint().lower() > MAX_BODY as u64 {
        return Err(TOO_LARGE);
    }
    let body = Limited::new(request.into_body(), MAX_BODY).collect();
    let body = timeout(Duration::from_secs(10), body).await.map_err(|_| INVALID)?.map_err(|_| TOO_LARGE)?.to_bytes();
    let request: PairRequest = serde_json::from_slice(&body).map_err(|_| INVALID)?;
    let worker = core.clone();
    let response = spawn_blocking(move || worker.pairing.complete(&worker, request)).await.map_err(|_| INTERNAL)?;
    match response {
        Ok(Some(response)) => {
            core.notify();
            Ok(json_reply(StatusCode::OK, &response))
        }
        Ok(None) => Err(Failure(StatusCode::UNAUTHORIZED, "pairing_rejected", "Код недействителен или истёк.")),
        Err(_) => Err(INTERNAL),
    }
}

async fn command(
    core: &Arc<Core>,
    device: String,
    request: &Request<Incoming>,
    action: impl FnOnce(&Core) -> Outcome + Send + 'static,
) -> Result<Reply, Failure> {
    let id = request.headers().get("x-request-id").and_then(|id| id.to_str().ok()).and_then(parse_uuid);
    let id = id.ok_or(Failure(StatusCode::BAD_REQUEST, "invalid_request_id", "Требуется UUID в X-Request-Id."))?;
    let key = format!("{device}:{}:{id}", request.uri().path());
    let core = core.clone();
    // Отдельная задача: начатая команда доводится до конца, даже если телефон отключился.
    let task = tokio::spawn(async move {
        let worker = core.clone();
        let checked = move || match worker.store.get().devices.iter().any(|d| d.id == device) {
            true => Ok(()),
            false => Err(Outcome::failed("Доступ устройства отозван.")),
        };
        let worker = core.clone();
        core.commands.run(key, move || checked().map_or_else(|refused| refused, |()| action(&worker))).await
    });
    let outcome = task.await.map_err(|_| INTERNAL)?;
    Ok(json_reply(if outcome.success { StatusCode::OK } else { StatusCode::CONFLICT }, &outcome))
}

fn parse_uuid(text: &str) -> Option<String> {
    let digits = text.trim().replace('-', "").to_lowercase();
    (digits.len() == 32 && digits.bytes().all(|b| b.is_ascii_hexdigit())).then_some(digits)
}

/// Поток состояния: снимок каждые две секунды, пока телефон подключён и доступ не отозван.
fn events(core: Arc<Core>, device: String) -> Reply {
    let (sender, receiver) = mpsc::channel::<Bytes>(1);
    tokio::spawn(async move {
        let _online = Online::new(core.clone(), device.clone());
        let authorized = || core.store.get().devices.iter().any(|d| d.id == device);
        while authorized() {
            let worker = core.clone();
            let Ok(state) = spawn_blocking(move || state(&worker)).await else { return };
            if !authorized() {
                break;
            }
            if sender.send(format!("data: {state}\n\n").into()).await.is_err() {
                return;
            }
            tokio::select! {
                () = sleep(EVENT_INTERVAL) => core.store.touch(&device),
                () = sender.closed() => return,
            }
        }
        let _ = sender.send("event: revoked\ndata: {}\n\n".into()).await;
    });
    let mut reply = Response::new(Events(receiver).boxed());
    reply.headers_mut().insert(CONTENT_TYPE, "text/event-stream".parse().expect("верный заголовок"));
    reply.headers_mut().insert(CACHE_CONTROL, "no-store".parse().expect("верный заголовок"));
    reply
}

fn state(core: &Core) -> String {
    let computer_id = core.store.get().computer_id.clone();
    json!({
        "computerId": computer_id, "locked": commands::is_locked(), "apps": core.apps.list(), "monitoring": *core.monitor.sample(),
    })
    .to_string()
}

struct Events(mpsc::Receiver<Bytes>);

impl Body for Events {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        self.0.poll_recv(context).map(|message| message.map(|bytes| Ok(Frame::data(bytes))))
    }
}

/// Отмечает телефон подключённым, пока открыт хотя бы один его поток состояния.
struct Online {
    core: Arc<Core>,
    device: String,
}

impl Online {
    fn new(core: Arc<Core>, device: String) -> Self {
        *core.online.lock().entry(device.clone()).or_default() += 1;
        core.notify();
        Self { core, device }
    }
}

impl Drop for Online {
    fn drop(&mut self) {
        let mut online = self.core.online.lock();
        if let Some(streams) = online.get_mut(&self.device) {
            *streams -= 1;
            if *streams == 0 {
                online.remove(&self.device);
            }
        }
        drop(online);
        self.core.notify();
    }
}

/// Не больше 120 запросов в минуту с одного адреса.
#[derive(Default)]
pub struct Limiter {
    windows: parking_lot::Mutex<HashMap<Ipv4Addr, (Instant, u32)>>,
}

impl Limiter {
    fn allow(&self, address: Ipv4Addr) -> bool {
        let mut windows = self.windows.lock();
        windows.retain(|_, (started, _)| started.elapsed() < Duration::from_secs(60));
        let (_, count) = windows.entry(address).or_insert_with(|| (Instant::now(), 0));
        *count += 1;
        *count <= REQUESTS_PER_MINUTE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        net::Adapter,
        settings::tests::{LEGACY_FINGERPRINT, legacy, temporary},
    };
    use http_body_util::BodyExt;
    use hyper::client::conn::http1 as client;
    use serde_json::Value;
    use std::{net::SocketAddr, path::PathBuf};
    use tokio_rustls::{
        TlsConnector,
        rustls::{
            ClientConfig, DigitallySignedStruct, Error, SignatureScheme,
            client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
            crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature},
            pki_types::{CertificateDer, ServerName, UnixTime},
        },
    };

    /// Как Android-клиент: доверяет только сертификату с отпечатком из QR-кода.
    #[derive(Debug)]
    struct Pin(String, Arc<CryptoProvider>);

    impl ServerCertVerifier for Pin {
        fn verify_server_cert(
            &self,
            cert: &CertificateDer,
            _: &[CertificateDer],
            _: &ServerName,
            _: &[u8],
            _: UnixTime,
        ) -> Result<ServerCertVerified, Error> {
            if identity::sha256_hex(cert) == self.0 {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(Error::General("чужой сертификат".into()))
            }
        }
        fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            verify_tls12_signature(m, c, d, &self.1.signature_verification_algorithms)
        }
        fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            verify_tls13_signature(m, c, d, &self.1.signature_verification_algorithms)
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.1.signature_verification_algorithms.supported_schemes()
        }
    }

    struct Phone {
        address: SocketAddr,
        fingerprint: String,
        token: String,
    }

    impl Phone {
        #[expect(deprecated)]
        async fn open(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Response<Incoming> {
            let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
            let config = ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().unwrap();
            let config = config.dangerous().with_custom_certificate_verifier(Arc::new(Pin(self.fingerprint.clone(), provider))).with_no_client_auth();
            let stream = TcpStream::connect(self.address).await.unwrap();
            let stream = TlsConnector::from(Arc::new(config)).connect("pc-remote.local".try_into().unwrap(), stream).await.unwrap();
            let (mut sender, connection) = client::handshake(TokioIo::new(stream)).await.unwrap();
            tokio::spawn(connection);
            let mut request = Request::builder().method(method).uri(path).header("host", "pc");
            if !self.token.is_empty() {
                request = request.header("authorization", format!("Bearer {}", self.token));
            }
            for (name, value) in headers {
                request = request.header(*name, *value);
            }
            sender.send_request(request.body(Full::new(Bytes::from(body.to_owned()))).unwrap()).await.unwrap()
        }

        async fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, Value) {
            let response = self.open(method, path, headers, body).await;
            let status = response.status().as_u16();
            let body = response.into_body().collect().await.unwrap().to_bytes();
            (status, serde_json::from_slice(&body).unwrap())
        }

        async fn get(&self, path: &str) -> (u16, Value) {
            self.send("GET", path, &[], "").await
        }
    }

    fn adapter() -> Adapter {
        Adapter { index: 0, id: "{TEST}".into(), name: "Тест".into(), addresses: vec![("192.168.1.10".parse().unwrap(), 24)], home: true }
    }

    /// Сервер на свободном локальном порту с отдельными настройками; QR-код уже показан.
    async fn start() -> (Arc<Core>, PathBuf, Phone, String) {
        let path = temporary();
        let core = Arc::new(Core::open(path.clone()).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let phone = Phone { address: listener.local_addr().unwrap(), fingerprint: core.identity.fingerprint.clone(), token: String::new() };
        tokio::spawn(serve(core.clone(), listener));
        let code: Value = serde_json::from_str(&core.pairing.start(&core, &adapter())).unwrap();
        // Ровно те проверки, что делает Android при сканировании.
        assert_eq!(code["v"], 1);
        assert!(code["id"].as_str().unwrap().len() == 32 && code["cert"].as_str().unwrap().len() == 64);
        assert!((32..=128).contains(&code["secret"].as_str().unwrap().len()));
        assert_eq!(code["hosts"], json!(["192.168.1.10"]));
        let secret = code["secret"].as_str().unwrap().to_owned();
        (core, path, phone, secret)
    }

    async fn next_event(response: &mut Response<Incoming>) -> String {
        let mut event = Vec::new();
        while !event.ends_with(b"\n\n") {
            let frame = timeout(Duration::from_secs(15), response.body_mut().frame()).await.expect("событие не пришло");
            event.extend(frame.unwrap().unwrap().into_data().unwrap());
        }
        String::from_utf8(event).unwrap()
    }

    #[tokio::test]
    async fn phone_pairs_reads_state_and_loses_access() {
        let (core, path, mut phone, secret) = start().await;

        let (status, health) = phone.get("/api/v1/health").await;
        assert_eq!((status, health["status"].as_str()), (200, Some("ok")));
        assert_eq!(health["computerId"], core.store.get().computer_id);
        for path in ["/api/v1/apps", "/api/v1/auth/check", "/api/v1/events"] {
            assert_eq!(phone.get(path).await.0, 401, "{path}");
        }
        for path in ["/api/v1/commands/lock", "/api/v1/commands/shutdown", "/api/v1/apps/x/exit", "/api/v1/apps/terminate-all"] {
            assert_eq!(phone.send("POST", path, &[], "").await.0, 401, "{path}");
        }

        assert_eq!(phone.send("POST", "/api/v1/pair", &[], "{").await.0, 400);
        assert_eq!(phone.send("POST", "/api/v1/pair", &[], &"x".repeat(17 * 1024)).await.0, 413);
        assert_eq!(phone.send("POST", "/api/v1/pair", &[], r#"{"secret":"не тот","deviceName":"Чужой"}"#).await.1["code"], "pairing_rejected");
        let request = json!({ "secret": secret, "deviceName": " Тестовый телефон " }).to_string();
        let (status, paired) = phone.send("POST", "/api/v1/pair", &[], &request).await;
        assert_eq!(status, 200);
        assert_eq!(paired["computerId"], health["computerId"]);
        assert_eq!(paired["certificateSha256"], phone.fingerprint);
        assert_eq!(phone.send("POST", "/api/v1/pair", &[], &request).await.0, 401, "код одноразовый");
        assert_eq!(core.pairing.paired().as_deref(), Some("Тестовый телефон"));
        phone.token = paired["token"].as_str().unwrap().into();

        // На диске только хэш токена.
        let saved = crate::settings::Store::open(path).unwrap().get().clone();
        assert_eq!(saved.devices[0].token_hash, pairing::token_hash(&phone.token));
        assert_eq!(saved.paired_interface_ids, ["{TEST}"]);

        assert_eq!(phone.get("/api/v1/auth/check").await.1["authorized"], true);
        assert!(phone.get("/api/v1/apps").await.1.is_array());
        assert_eq!(phone.get("/api/v1/unknown").await.0, 404);
        assert_eq!(phone.send("POST", "/api/v1/commands/lock", &[], "").await.1["code"], "invalid_request_id");
        let id = [("X-Request-Id", "2f1c7b1e-6f0a-4a57-9c3e-0d6b8f2f9a11")];
        let (status, refused) = phone.send("POST", "/api/v1/apps/nonexistent/terminate", &id, "").await;
        assert_eq!((status, refused["success"].as_bool()), (409, Some(false)));

        let mut events = phone.open("GET", "/api/v1/events", &[], "").await;
        assert_eq!(events.headers()[CONTENT_TYPE], "text/event-stream");
        let first = next_event(&mut events).await;
        let first: Value = serde_json::from_str(first.strip_prefix("data: ").unwrap().strip_suffix("\n\n").unwrap()).unwrap();
        assert_eq!(first["computerId"], health["computerId"]);
        assert!(first["apps"].is_array() && first.get("locked").is_some());
        let monitoring = &first["monitoring"];
        assert!(monitoring["cpu"]["name"].is_string() && monitoring["cpu"]["load"].is_number() && monitoring["gpus"].is_array());
        assert!(monitoring["memory"]["usage"].is_number() && monitoring["uptimeSeconds"].as_u64().unwrap() > 0);
        assert_eq!(core.online.lock().len(), 1);
        let second = next_event(&mut events).await;
        assert!(!second.contains(monitoring["sampledAt"].as_str().unwrap()), "показатели обновляются");

        core.store.update(|settings| settings.devices.clear()).unwrap();
        while next_event(&mut events).await != "event: revoked\ndata: {}\n\n" {}
        assert!(events.body_mut().frame().await.is_none());
        assert_eq!(phone.get("/api/v1/auth/check").await.0, 401);
        assert!(core.online.lock().is_empty());
    }

    /// Телефон хранит прежние отпечаток и токен и после обновления компьютера с версии 1.0.x ничего не замечает.
    #[tokio::test]
    async fn phone_paired_with_version_1_0_keeps_access() {
        let core = Arc::new(Core::open(legacy()).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(serve(core, listener));
        let phone = Phone { address, fingerprint: LEGACY_FINGERPRINT.into(), token: "legacy-token".into() };
        assert_eq!(phone.get("/api/v1/auth/check").await.0, 200);
        let mut events = phone.open("GET", "/api/v1/events", &[], "").await;
        assert!(next_event(&mut events).await.starts_with("data: "));
    }

    #[tokio::test]
    async fn wrong_codes_and_frequent_requests_are_limited() {
        let (core, _, phone, secret) = start().await;
        let pair = |secret: &str| json!({ "secret": secret }).to_string();
        for _ in 0..8 {
            assert_eq!(phone.send("POST", "/api/v1/pair", &[], &pair("мимо")).await.0, 401);
        }
        assert_eq!(phone.send("POST", "/api/v1/pair", &[], &pair(&secret)).await.0, 401, "попытки исчерпаны");
        let mut statuses = Vec::new();
        for _ in 0..REQUESTS_PER_MINUTE {
            statuses.push(core.limiter.allow(Ipv4Addr::LOCALHOST));
        }
        assert!(statuses[0] && !statuses[statuses.len() - 1]);
        assert_eq!(phone.get("/api/v1/health").await.0, 429);
    }

    #[tokio::test]
    async fn busy_port_is_replaced_only_while_no_phone_depends_on_it() {
        let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = taken.local_addr().unwrap().port();
        let core = Core::open(temporary()).unwrap();
        core.store.update(|s| s.port = port).unwrap();
        let moved = bind(&core, Ipv4Addr::LOCALHOST).await.unwrap().local_addr().unwrap().port();
        assert!(moved != port && core.store.get().port == moved);

        let device = crate::settings::Device {
            id: "1".into(),
            name: "Телефон".into(),
            token_hash: "0".repeat(64),
            created_utc: String::new(),
            last_seen_utc: None,
        };
        core.store.update(|s| (s.port, s.devices) = (port, vec![device])).unwrap();
        assert!(bind(&core, Ipv4Addr::LOCALHOST).await.is_err());
        assert_eq!(core.store.get().port, port);
    }

    /// Сервер для tests/Test-Android.ps1: три минуты ждёт настоящий Android-клиент.
    /// Данные для подключения кладёт в файл из `PCREMOTE_SESSION`.
    #[tokio::test]
    #[ignore = "нужен эмулятор Android"]
    async fn android_session() {
        let core = Arc::new(Core::open(temporary()).unwrap());
        core.store.update(|settings| settings.computer_name = "Проверка PC Remote".into()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(serve(core.clone(), listener));
        let code: Value = serde_json::from_str(&core.pairing.start(&core, &adapter())).unwrap();
        let session = json!({ "id": code["id"], "port": port, "cert": code["cert"], "secret": code["secret"] });
        std::fs::write(std::env::var("PCREMOTE_SESSION").unwrap(), session.to_string()).unwrap();
        sleep(pairing::LIFETIME).await;
    }
}
