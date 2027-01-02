//! Доступ через интернет. Программа сама держит исходящее соединение с сервером-посредником (плагин «PC Remote»
//! в админке), а телефон получает через него тот же TLS с отпечатком сертификата, что и дома: посредник видит только шифр.
//!
//! Разговор с посредником: запрос HTTP с `Upgrade`, строка с ключом, в ответ байт [`ACCEPTED`]. Пока телефона нет,
//! приходят нули, по ним видно, что связь жива. Первый ненулевой байт — начало TLS от телефона, и с этого места
//! соединение обслуживается как обычное, а для следующего телефона открывается новое.

use crate::{
    Core, identity,
    server::{self, Peer},
};
use std::{fmt::Display, io, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpStream,
    task::JoinSet,
    time::{sleep, timeout},
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{ClientConfig, RootCertStore, crypto, pki_types::ServerName},
};

const PROTOCOL: &str = "pc-remote";
const ACCEPTED: u8 = 1;
/// Нули приходят раз в 25 секунд; если их нет дольше, соединение мертво, хотя система об этом ещё не знает.
const SILENCE: Duration = Duration::from_secs(70);
const RETRY: Duration = Duration::from_secs(1);
const MAX_PHONES: usize = 32;

/// Состояние связи с посредником для окна.
#[derive(Clone, Default, PartialEq)]
pub enum Link {
    #[default]
    Off,
    Connecting,
    Ready,
    Failed(String),
}

/// Строка подключения из плагина: `https://сервер/путь#ключ`.
#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub host: String,
    port: u16,
    path: String,
    key: String,
}

impl Address {
    pub fn parse(text: &str) -> Option<Self> {
        let (url, key) = text.trim().strip_prefix("https://")?.split_once('#')?;
        let (host, path) = url.split_once('/')?;
        let (host, port) = match host.split_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (host, 443),
        };
        // Из этих строк собирается запрос: пробел или перевод строки в них изменил бы его смысл.
        let plain = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic());
        let named = host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        (named && [host, path, key].into_iter().all(plain)).then(|| Self { host: host.into(), port, path: path.into(), key: key.into() })
    }

    /// Адрес посредника для телефона, без ключа.
    pub fn url(&self) -> String {
        format!("https://{}:{}/{}", self.host, self.port, self.path)
    }

    /// Ключ для телефонов: по нему компьютер находят, но выдать себя за компьютер с ним нельзя.
    pub fn phone_key(&self) -> String {
        identity::sha256_hex(self.key.as_bytes())
    }
}

/// Держит связь с посредником, пока он указан в настройках.
pub async fn run(core: Arc<Core>) {
    run_with(core, RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.into() }).await;
}

pub async fn run_with(core: Arc<Core>, roots: RootCertStore) {
    let connector = connector(roots);
    loop {
        let address = core.store.get().relay.as_deref().and_then(Address::parse);
        core.set_link(if address.is_some() { Link::Connecting } else { Link::Off });
        let work = async {
            match &address {
                Some(address) => keep(&core, address, &connector).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = work => {}
            () = core.relay_changed.notified() => {}
        }
        // Сеансы экрана живут отдельно от соединений, которые их открыли.
        for (_, session) in core.screens.lock().drain() {
            session.abort();
        }
    }
}

// Устаревшим ring назван из-за отсутствия постквантового обмена ключами, см. identity.rs.
#[expect(deprecated)]
fn connector(roots: RootCertStore) -> TlsConnector {
    let config = ClientConfig::builder_with_provider(Arc::new(crypto::ring::default_provider()));
    let config = config.with_safe_default_protocol_versions().expect("ring знает TLS 1.2 и 1.3");
    TlsConnector::from(Arc::new(config.with_root_certificates(roots).with_no_client_auth()))
}

/// Одно соединение всегда ждёт телефон. Занятое уходит в отдельную задачу, на его место встаёт новое.
async fn keep(core: &Arc<Core>, address: &Address, connector: &TlsConnector) {
    let tls = TlsAcceptor::from(core.identity.tls.clone());
    // Вместе с набором закрываются и соединения телефонов: доступ отключили — он прекратился сразу.
    let mut phones = JoinSet::new();
    let mut pause = RETRY;
    loop {
        while phones.try_join_next().is_some() || phones.len() >= MAX_PHONES && phones.join_next().await.is_some() {}
        let connected = timeout(Duration::from_secs(20), connect(address, connector)).await;
        let result = match connected.unwrap_or_else(|_| Err(format!("Сервер {} не отвечает.", address.host))) {
            Ok(stream) => {
                core.set_link(Link::Ready);
                pause = RETRY;
                wait(stream).await.map_err(|error| format!("Связь с {} прервалась: {error}", address.host))
            }
            Err(reason) => Err(reason),
        };
        match result {
            Ok(stream) => {
                phones.spawn(server::connection(core.clone(), tls.clone(), stream, Peer::Relay));
            }
            Err(reason) => {
                core.set_link(Link::Failed(reason));
                sleep(pause).await;
                pause = (pause * 2).min(Duration::from_secs(30));
            }
        }
    }
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + 'static> Stream for T {}

/// Открывает соединение с посредником и представляется ему.
async fn connect(address: &Address, connector: &TlsConnector) -> Result<BufReader<impl Stream + use<>>, String> {
    let Address { host, port, path, key } = address;
    let lost = |error: io::Error| format!("Связь с {host} прервалась: {error}");
    let name = ServerName::try_from(host.clone()).map_err(|_| format!("Неверный адрес сервера: {host}"))?;
    let tcp = TcpStream::connect((host.as_str(), *port)).await.map_err(|error| format!("Не удаётся связаться с {host}: {error}"))?;
    tcp.set_nodelay(true).map_err(lost)?;
    let untrusted = |error: io::Error| format!("Защищённое соединение с {host} не установлено: {error}");
    let mut stream = BufReader::new(connector.connect(name, tcp).await.map_err(untrusted)?);

    let request = format!("GET /{path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: Upgrade\r\nUpgrade: {PROTOCOL}\r\n\r\n");
    send(&mut stream, request).await.map_err(lost)?;
    let mut status = String::new();
    stream.read_line(&mut status).await.map_err(lost)?;
    match status.split(' ').nth(1) {
        Some("101") => {}
        // Без входа админка не говорит даже, есть ли у неё такой плагин, и просит войти.
        Some("401" | "404") => return Err(format!("На сервере {host} не включён плагин PC Remote.")),
        _ => return Err(format!("Сервер {host} ответил отказом: {}", status.trim())),
    }
    let mut header = String::new();
    while stream.read_line(&mut header).await.map_err(lost)? > 2 {
        header.clear();
    }

    send(&mut stream, format!("{key}\n")).await.map_err(lost)?;
    match stream.read_u8().await {
        Ok(ACCEPTED) => Ok(stream),
        _ => Err(format!("Сервер {host} не узнал ключ. Создайте в плагине PC Remote новый.")),
    }
}

async fn send(stream: &mut (impl AsyncWrite + Unpin), text: impl Display) -> io::Result<()> {
    stream.write_all(text.to_string().as_bytes()).await?;
    stream.flush().await
}

/// Ждёт телефон. Первый байт его TLS остаётся непрочитанным.
async fn wait<S: Stream>(mut stream: BufReader<S>) -> io::Result<BufReader<S>> {
    loop {
        let received = timeout(SILENCE, stream.fill_buf()).await.map_err(|_| io::ErrorKind::TimedOut)??;
        let (length, zeros) = (received.len(), received.iter().take_while(|&&byte| byte == 0).count());
        if length == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        stream.consume(zeros);
        if zeros < length {
            return Ok(stream);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        server::tests::{Phone, next_event},
        settings::tests::{LEGACY_FINGERPRINT, legacy},
    };
    use http_body_util::BodyExt;
    use tokio::net::TcpListener;
    use tokio_rustls::rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer},
    };

    #[test]
    fn address_is_checked_before_use() {
        let address = Address::parse(" https://pc.example/api/plugin/pc-remote/tunnel#abc_-123 \n").unwrap();
        assert_eq!((address.host.as_str(), address.port, address.key.as_str()), ("pc.example", 443, "abc_-123"));
        assert_eq!(address.url(), "https://pc.example:443/api/plugin/pc-remote/tunnel");
        assert_eq!(Address::parse("https://localhost:8443/t#k").unwrap().port, 8443);
        // Посредник знает только хэш от этого значения, поэтому оно не должно меняться от версии к версии.
        assert_eq!(address.phone_key(), identity::sha256_hex(b"abc_-123"));
        for wrong in [
            "",
            "http://pc.example/t#k",
            "https://pc.example/t",
            "https://pc.example#k",
            "https://a b/t#k",
            "https://a/t\r\nX: y#k",
            "https://a:x/t#k",
            "https://a[b/t#k",
        ] {
            assert_eq!(Address::parse(wrong), None, "{wrong}");
        }
    }

    /// Посредник в миниатюре: принимает компьютер по ключу, шлёт ему нули, а потом соединяет с телефоном.
    async fn middleman(listener: TcpListener, tls: TlsAcceptor, key: &'static str) -> impl Stream {
        let (stream, _) = listener.accept().await.unwrap();
        let mut computer = BufReader::new(tls.accept(stream).await.unwrap());
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            computer.read_line(&mut head).await.unwrap();
        }
        assert!(head.starts_with("GET /api/plugin/pc-remote/tunnel HTTP/1.1\r\n") && head.contains("Upgrade: pc-remote\r\n"));
        send(&mut computer, "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: pc-remote\r\n\r\n").await.unwrap();
        let mut line = String::new();
        computer.read_line(&mut line).await.unwrap();
        assert_eq!(line, format!("{key}\n"));
        computer.write_all(&[ACCEPTED, 0, 0]).await.unwrap();
        computer.flush().await.unwrap();
        sleep(Duration::from_millis(100)).await;
        computer.write_all(&[0]).await.unwrap();
        computer
    }

    #[tokio::test]
    async fn phone_works_through_the_middleman_but_cannot_pair() {
        let issued = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let certificate = CertificateDer::from(issued.cert.der().to_vec());
        let key = PrivateKeyDer::Pkcs8(issued.signing_key.serialize_der().into());
        #[expect(deprecated)]
        let config = ServerConfig::builder_with_provider(Arc::new(crypto::ring::default_provider())).with_safe_default_protocol_versions().unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config.with_no_client_auth().with_single_cert(vec![certificate.clone()], key).unwrap()));
        let mut roots = RootCertStore::empty();
        roots.add(certificate).unwrap();

        let core = Arc::new(Core::open(legacy()).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        core.store.update(|s| s.relay = Some(format!("https://localhost:{port}/api/plugin/pc-remote/tunnel#the-key"))).unwrap();
        tokio::spawn(run_with(core.clone(), roots));
        let tunnel = timeout(Duration::from_secs(5), middleman(listener, acceptor, "the-key")).await.unwrap();
        assert!(core.link() == Link::Ready);

        let address = "127.0.0.1:9".parse().unwrap();
        let phone = Phone { address, fingerprint: LEGACY_FINGERPRINT.into(), token: "legacy-token".into() };
        // Тот же TLS с отпечатком, что и дома, внутри соединения с посредником.
        let mut events = phone.open_over(tunnel, "GET", "/api/v1/events", &[], "").await;
        let state = next_event(&mut events).await;
        let state: serde_json::Value = serde_json::from_str(state.strip_prefix("data: ").unwrap()).unwrap();
        assert_eq!(state["relay"]["url"], format!("https://localhost:{port}/api/plugin/pc-remote/tunnel"));
        assert_eq!(state["relay"]["key"], identity::sha256_hex(b"the-key"));

        let (near, far) = tokio::io::duplex(4096);
        tokio::spawn(server::connection(core.clone(), TlsAcceptor::from(core.identity.tls.clone()), far, Peer::Relay));
        let refused = phone.open_over(near, "POST", "/api/v1/pair", &[], "{}").await;
        assert_eq!(refused.status(), 403, "сопряжение только в своей сети");

        // Доступ отключили: соединение телефона обрывается сразу.
        core.store.update(|s| s.relay = None).unwrap();
        core.relay_changed.notify_one();
        let cut = async { while events.body_mut().frame().await.is_some_and(|frame| frame.is_ok()) {} };
        timeout(Duration::from_secs(1), cut).await.expect("соединение пережило отключение");
        assert!(core.link() == Link::Off);
    }
}
