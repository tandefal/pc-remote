//! Настройки: JSON, зашифрованный DPAPI текущего пользователя.
//! Имена полей и PFX совпадают с форматом версий 1.0.x, поэтому обновление сохраняет привязки телефонов.

use crate::{clock, identity};
use parking_lot::{Mutex, MutexGuard};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use windows::Win32::{
    Foundation::{HLOCAL, LocalFree},
    Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData},
};

const ENTROPY: &[u8] = b"PCRemote.Settings.v1";

/// Вне динамического диапазона 49152–65535: его куски Windows резервирует под Hyper-V, WSL и Docker,
/// и занять такой порт нельзя.
pub const DEFAULT_PORT: u16 = 39821;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Settings {
    pub computer_id: String,
    pub computer_name: String,
    pub port: u16,
    pub accent_id: String,
    pub show_desktop_widget: bool,
    pub desktop_widget_topmost: bool,
    pub desktop_widget_left: Option<f64>,
    pub desktop_widget_top: Option<f64>,
    pub devices: Vec<Device>,
    pub paired_interface_ids: Vec<String>,
    pub certificate_pfx: Option<String>,
    pub certificate_password: Option<String>,
    /// Строка подключения к посреднику для доступа через интернет, см. relay.rs.
    pub relay: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub token_hash: String,
    pub created_utc: String,
    #[serde(default)]
    pub last_seen_utc: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            computer_id: identity::random_hex(),
            computer_name: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Компьютер".into()),
            port: DEFAULT_PORT,
            accent_id: "mint".into(),
            show_desktop_widget: false,
            desktop_widget_topmost: false,
            desktop_widget_left: None,
            desktop_widget_top: None,
            devices: Vec::new(),
            paired_interface_ids: Vec::new(),
            certificate_pfx: None,
            certificate_password: None,
            relay: None,
        }
    }
}

impl Settings {
    fn is_valid(&self) -> bool {
        !self.computer_id.trim().is_empty()
            && self.port != 0
            && self.paired_interface_ids.iter().all(|id| !id.trim().is_empty())
            && self.devices.iter().all(|d| d.token_hash.len() == 64 && d.token_hash.bytes().all(|b| b.is_ascii_hexdigit()))
    }
}

pub struct Store {
    path: PathBuf,
    settings: Mutex<Settings>,
    /// Время последнего подключения меняется на каждом запросе, на диск попадает раз в минуту.
    unsaved: AtomicBool,
}

impl Store {
    /// При ошибке хранилище не создаётся, поэтому нечитаемый файл никогда не будет перезаписан.
    pub fn open(path: PathBuf) -> Result<Self, &'static str> {
        let settings = match fs::read(&path) {
            Ok(data) => {
                let json = dpapi(&data, false).map_err(|_| "Не удалось расшифровать настройки. Исходный файл сохранён.")?;
                let parsed = serde_json::from_slice::<Settings>(&json).ok().filter(Settings::is_valid);
                parsed.ok_or("Настройки повреждены. Исходный файл сохранён.")?
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Settings::default(),
            Err(_) => return Err("Не удалось прочитать настройки. Проверьте доступ к файлу."),
        };
        Ok(Self { path, settings: Mutex::new(settings), unsaved: AtomicBool::new(false) })
    }

    pub fn get(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock()
    }

    /// Сначала диск, потом память: если запись не удалась, настройки остаются прежними.
    pub fn update<T>(&self, change: impl FnOnce(&mut Settings) -> T) -> io::Result<T> {
        let mut current = self.settings.lock();
        let mut next = current.clone();
        let result = change(&mut next);
        write(&self.path, &next)?;
        *current = next;
        Ok(result)
    }

    pub fn touch(&self, device_id: &str) {
        if let Some(device) = self.settings.lock().devices.iter_mut().find(|d| d.id == device_id) {
            device.last_seen_utc = Some(clock::now_iso());
            self.unsaved.store(true, Ordering::Relaxed);
        }
    }

    pub fn flush(&self) -> io::Result<()> {
        if self.unsaved.swap(false, Ordering::Relaxed) {
            self.update(|_| ()).inspect_err(|_| self.unsaved.store(true, Ordering::Relaxed))?;
        }
        Ok(())
    }
}

fn write(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let data = dpapi(&serde_json::to_vec(settings)?, true)?;
    let temporary = path.with_extension("dat.tmp");
    write_synced(&temporary, &data)?;
    fs::rename(temporary, path)
}

/// Дожидается записи на диск, чтобы после сбоя питания файл не оказался пустым.
pub fn write_synced(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(data)?;
    file.sync_all()
}

fn dpapi(data: &[u8], protect: bool) -> windows::core::Result<Vec<u8>> {
    let blob = |bytes: &[u8]| CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() };
    let (input, entropy, mut output) = (blob(data), blob(ENTROPY), CRYPT_INTEGER_BLOB::default());
    unsafe {
        if protect {
            CryptProtectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)?;
        } else {
            CryptUnprotectData(&input, None, Some(&entropy), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)?;
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(result)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::identity::{Identity, sha256_hex};

    pub fn temporary() -> PathBuf {
        std::env::temp_dir().join("PCRemoteTests").join(identity::random_hex()).join("settings.dat")
    }

    #[test]
    fn saved_settings_are_encrypted_and_come_back() {
        let path = temporary();
        let store = Store::open(path.clone()).unwrap();
        store.update(|s| s.computer_name = "Домашний ПК".into()).unwrap();
        assert_eq!(Store::open(path.clone()).unwrap().get().computer_name, "Домашний ПК");
        assert!(!String::from_utf8_lossy(&fs::read(path).unwrap()).contains("ComputerName"));
    }

    #[test]
    fn unreadable_file_is_kept() {
        let path = temporary();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for data in [vec![1, 2, 3], dpapi(b"null", true).unwrap(), dpapi(br#"{"ComputerId":"","Port":1}"#, true).unwrap()] {
            fs::write(&path, &data).unwrap();
            assert!(Store::open(path.clone()).is_err());
            assert_eq!(fs::read(&path).unwrap(), data);
        }
    }

    #[test]
    fn failed_write_leaves_settings_unchanged() {
        let path = temporary();
        let store = Store::open(path.clone()).unwrap();
        fs::create_dir_all(&path).unwrap();
        assert!(store.update(|s| s.accent_id = "rose".into()).is_err());
        assert_eq!(store.get().accent_id, "mint");
    }

    /// Отпечаток сертификата из файла версии 1.0.x: его помнит привязанный телефон. Токен телефона — `legacy-token`.
    pub const LEGACY_FINGERPRINT: &str = "72c84251a1496428d30327a83c8bd7f9cf657dff3caf63f870aaa4c6332e38a4";

    /// Настройки версии 1.0.x: сертификат выпущен Windows, имена полей и даты записаны .NET.
    pub fn legacy() -> PathBuf {
        let path = temporary();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, dpapi(include_bytes!("../tests/settings-1.0.json"), true).unwrap()).unwrap();
        path
    }

    #[test]
    fn settings_of_version_1_0_keep_phones_paired() {
        let store = Store::open(legacy()).unwrap();
        assert_eq!(Identity::load(&store).unwrap().fingerprint, LEGACY_FINGERPRINT);
        let settings = store.get().clone();
        assert_eq!((settings.computer_name.as_str(), settings.port, settings.accent_id.as_str()), ("Домашний ПК", 49821, "rose"));
        assert_eq!(settings.desktop_widget_left, Some(1514.5));
        assert_eq!(settings.devices[0].token_hash, sha256_hex(b"legacy-token").to_uppercase());
        assert!(clock::describe(settings.devices[0].last_seen_utc.as_deref().unwrap()).unwrap().starts_with("19.12.2026 в "));
    }
}
