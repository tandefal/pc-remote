//! Случайные значения, хэши и сертификат компьютера. Телефон запоминает SHA-256 сертификата из QR-кода.

use crate::settings::Store;
use p12::PFX;
use rcgen::{CertificateParams, DnType, KeyPair, KeyUsagePurpose, date_time_ymd};
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use std::sync::Arc;
use tokio_rustls::rustls::{
    ServerConfig, crypto,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub struct Identity {
    pub fingerprint: String,
    pub tls: Arc<ServerConfig>,
}

impl Identity {
    /// Открывает сохранённый сертификат или выпускает новый при первом запуске.
    pub fn load(store: &Store) -> Result<Self, String> {
        let saved = {
            let settings = store.get();
            settings.certificate_pfx.clone().zip(settings.certificate_password.clone())
        };
        let (pfx, password) = match saved {
            Some(saved) => saved,
            None => {
                let created = issue(&store.get().computer_id).ok_or("Не удалось создать сертификат.")?;
                store
                    .update(|s| (s.certificate_pfx, s.certificate_password) = (Some(created.0.clone()), Some(created.1.clone())))
                    .map_err(|error| format!("Не удалось сохранить сертификат: {error}"))?;
                created
            }
        };
        Self::open(&pfx, &password).ok_or_else(|| "Сертификат в настройках повреждён.".into())
    }

    // Устаревшим ring назван из-за отсутствия постквантового обмена ключами. В домашней сети он не нужен,
    // а aws-lc-rs заметно тяжелее и требует компилятор C.
    #[expect(deprecated)]
    fn open(pfx: &str, password: &str) -> Option<Self> {
        let pfx = PFX::parse(&from_base64(pfx)?).ok()?;
        let certificate = pfx.cert_x509_bags(password).ok()?.into_iter().next()?;
        let key = pfx.key_bags(password).ok()?.into_iter().next()?;
        let fingerprint = sha256_hex(&certificate);
        let mut tls = ServerConfig::builder_with_provider(Arc::new(crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .ok()?
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(certificate)], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)))
            .ok()?;
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        Some(Self { fingerprint, tls: Arc::new(tls) })
    }
}

fn issue(computer_id: &str) -> Option<(String, String)> {
    let key = KeyPair::generate().ok()?;
    let mut params = CertificateParams::new(vec!["pc-remote.local".into()]).ok()?;
    params.distinguished_name.push(DnType::CommonName, format!("PC Remote {computer_id}"));
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.not_before = date_time_ymd(2026, 1, 1);
    params.not_after = date_time_ymd(2056, 1, 1);
    let certificate = params.self_signed(&key).ok()?;
    let password = secret::<32>();
    let pfx = PFX::new(certificate.der(), &key.serialize_der(), None, &password, "PC Remote")?;
    Some((base64(&pfx.to_der()), password))
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).expect("системный генератор случайных чисел недоступен");
    bytes
}

/// 128 случайных бит: идентификаторы компьютера, устройств, приложений и ошибок.
pub fn random_hex() -> String {
    hex(&random::<16>())
}

/// Секрет для QR-кода или токен устройства, base64url без дополнения.
pub fn secret<const N: usize>() -> String {
    base64(&random::<N>()).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, data).as_ref())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let bits = (0..3).fold(0, |bits, i| bits << 8 | u32::from(*chunk.get(i).unwrap_or(&0)));
        for i in 0..4 {
            out.push(if i <= chunk.len() { BASE64[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn from_base64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut count) = (Vec::with_capacity(text.len() / 4 * 3), 0u32, 0);
    for byte in text.trim_end_matches('=').bytes() {
        bits = bits << 6 | BASE64.iter().position(|&b| b == byte)? as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip() {
        for (plain, encoded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(plain.as_bytes()), encoded);
            assert_eq!(from_base64(encoded).unwrap(), plain.as_bytes());
        }
        assert!(from_base64("не base64").is_none());
        let token = secret::<48>();
        assert!(token.len() == 64 && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    }

    #[test]
    fn issued_certificate_opens() {
        let (pfx, password) = issue("0123456789abcdef0123456789abcdef").unwrap();
        assert_eq!(Identity::open(&pfx, &password).unwrap().fingerprint.len(), 64);
        assert!(Identity::open(&pfx, "другой пароль").is_none());
    }
}
