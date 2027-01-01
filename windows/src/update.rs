//! Обновление из GitHub Releases: программа скачивает новый `PCRemote.exe`, ставит его на своё место и перезапускается.
//! Запросы идут через HTTP-клиент Windows: он сам учитывает системный прокси.

use crate::{identity, settings::write_synced};
use serde::Deserialize;
use std::{
    env, fs, io,
    path::Path,
    process::{self, Command},
};
use windows::{
    Foundation::Uri,
    Security::Cryptography::CryptographicBuffer,
    Storage::Streams::IBuffer,
    Web::Http::{HttpClient, HttpStatusCode},
    Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    core::{Array, HSTRING, Owned},
};

const RELEASES: &str = "https://api.github.com/repos/tandefal/pc-remote/releases?per_page=100";
const DOWNLOADS: &str = "https://github.com/tandefal/pc-remote/releases/download/";
/// Файл релиза назван без версии: программа заменяет сама себя, и номер в имени устарел бы. Версию задаёт тег.
const FILE: &str = "PCRemote.exe";
const MAX_SIZE: u64 = 100 * 1024 * 1024;
/// Ключ запуска после обновления, за ним номер процесса прежней версии.
const AFTER: &str = "--after";

#[derive(Clone)]
pub struct Update {
    pub version: String,
    pub notes: String,
    url: String,
    sha256: String,
    size: u64,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

/// Новая версия, если она есть.
pub fn check() -> Result<Option<Update>, String> {
    let Some(json) = get(RELEASES).map_err(|_| "Не удалось связаться с GitHub. Проверьте интернет и повторите попытку.")?
    else {
        return Ok(None);
    };
    let releases: Vec<Release> = serde_json::from_slice(&json).map_err(|_| "GitHub вернул неожиданный ответ. Повторите попытку позже.")?;
    pick(releases, env!("CARGO_PKG_VERSION"))
}

/// Последний релиз с программой для Windows; выпуски только для Android пропускаются.
fn pick(releases: Vec<Release>, current: &str) -> Result<Option<Update>, String> {
    let latest = releases.into_iter().filter(|r| !r.draft && !r.prerelease).find_map(|release| {
        let asset = release.assets.into_iter().find(|asset| asset.name == FILE)?;
        Some((release.tag_name.trim_start_matches('v').to_owned(), asset, release.body.unwrap_or_default()))
    });
    let Some((version, asset, notes)) = latest else { return Ok(None) };
    if parse(&version) <= parse(current) {
        return Ok(None);
    }
    let sha256 = asset.digest.as_deref().and_then(|digest| digest.strip_prefix("sha256:")).unwrap_or_default().to_lowercase();
    let valid = sha256.len() == 64 && (1..=MAX_SIZE).contains(&asset.size) && asset.browser_download_url.starts_with(DOWNLOADS);
    if !valid {
        return Err(format!("У версии {version} на GitHub нет контрольной суммы, устанавливать её небезопасно."));
    }
    Ok(Some(Update { version, notes, url: asset.browser_download_url, sha256, size: asset.size }))
}

fn parse(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|part| part.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// Ставит новую версию на место работающей и запускает её. После этого программе остаётся только выйти.
pub fn install(update: &Update) -> Result<(), String> {
    let data = download(update)?;
    let program = env::current_exe().map_err(|error| error.to_string())?;
    replace(&program, &data).map_err(|error| format!("Не удалось заменить {}: {error}", program.display()))?;
    match Command::new(&program).args([AFTER, &process::id().to_string()]).spawn() {
        Ok(_) => Ok(()),
        Err(error) => Err(format!("Новая версия на месте, но не запустилась: {error}. Перезапустите PC Remote сами.")),
    }
}

fn download(update: &Update) -> Result<Vec<u8>, String> {
    const FAILED: &str = "Не удалось скачать обновление. Проверьте интернет и повторите попытку.";
    let data = get(&update.url).map_err(|_| FAILED)?.ok_or(FAILED)?;
    if data.len() as u64 != update.size || identity::sha256_hex(&data) != update.sha256 {
        return Err("Скачанный файл не совпал с контрольной суммой. Повторите попытку.".into());
    }
    Ok(data)
}

/// Работающий exe Windows не даёт перезаписать, но даёт переименовать.
/// Если новый файл не встал на место, прежний возвращается.
fn replace(program: &Path, data: &[u8]) -> io::Result<()> {
    let (new, old) = (program.with_extension("new"), program.with_extension("old"));
    let swap = || {
        write_synced(&new, data)?;
        fs::rename(program, &old)?;
        fs::rename(&new, program).inspect_err(|_| drop(fs::rename(&old, program)))
    };
    swap().inspect_err(|_| drop(fs::remove_file(&new)))
}

/// Первый запуск после обновления: прежняя версия ещё держит порт и место единственной копии, ждём её выхода.
pub fn wait_for_previous() {
    let previous = env::args().skip_while(|argument| argument != AFTER).nth(1).and_then(|id| id.parse().ok());
    if let Some(previous) = previous {
        wait_for_exit(previous);
    }
}

fn wait_for_exit(process: u32) {
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, process) {
            WaitForSingleObject(*Owned::new(process), 10_000);
        }
    }
}

/// Удаляет файл прежней версии. Вызывается, когда новая уже открыла настройки: до этого к прежней можно вернуться.
pub fn remove_previous() {
    if let Ok(program) = env::current_exe() {
        let _ = fs::remove_file(program.with_extension("old"));
    }
}

/// `None`, если страницы нет (у репозитория ещё нет релизов).
fn get(url: &str) -> windows::core::Result<Option<Vec<u8>>> {
    let client = HttpClient::new()?;
    client.DefaultRequestHeaders()?.UserAgent()?.TryParseAdd(&HSTRING::from(concat!("PCRemote/", env!("CARGO_PKG_VERSION"))))?;
    let response = client.GetAsync(&Uri::CreateUri(&HSTRING::from(url))?)?.join()?;
    if response.StatusCode()? == HttpStatusCode::NotFound {
        return Ok(None);
    }
    let buffer: IBuffer = response.EnsureSuccessStatusCode()?.Content()?.ReadAsBufferAsync()?.join()?;
    let mut bytes = Array::new();
    CryptographicBuffer::CopyToByteArray(&buffer, &mut bytes)?;
    Ok(Some(bytes.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        process::Child,
        time::{Duration, Instant},
    };

    fn releases(tag: &str, file: &str, digest: &str) -> Vec<Release> {
        let json = format!(
            r#"[{{"tag_name":"v9.0.0","draft":false,"prerelease":false,"body":null,"assets":[{{"name":"PCRemote-Android-9.0.0.apk","size":1,"digest":null,"browser_download_url":""}}]}},
                {{"tag_name":"{tag}","draft":false,"prerelease":false,"body":"Что нового","assets":[{{"name":"{file}","size":5,"digest":"{digest}","browser_download_url":"{DOWNLOADS}{tag}/{file}"}}]}}]"#
        );
        serde_json::from_str(&json).unwrap()
    }

    #[test]
    fn picks_newer_windows_release() {
        let digest = format!("sha256:{}", "ab".repeat(32));
        let found = pick(releases("v1.10.0", "PCRemote.exe", &digest), "1.9.3").unwrap().unwrap();
        assert_eq!((found.version.as_str(), found.notes.as_str()), ("1.10.0", "Что нового"));
        assert!(pick(releases("v1.9.3", "PCRemote.exe", &digest), "1.9.3").unwrap().is_none());
        assert!(pick(releases("v2.0.0", "PCRemote-Windows-2.0.0-Setup.exe", &digest), "1.9.3").unwrap().is_none());
        assert!(pick(releases("черновик", "PCRemote.exe", &digest), "1.9.3").unwrap().is_none());
        assert!(pick(releases("v2.0.0", "PCRemote.exe", "нет"), "1.9.3").is_err());
    }

    /// Копия ping вместо PC Remote: безобидная программа, которая работает заданное число секунд.
    fn running_program(seconds: u32) -> (PathBuf, Child) {
        let program = env::temp_dir().join("PCRemoteTests").join(identity::random_hex()).join(FILE);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::copy(r"C:\Windows\System32\ping.exe", &program).unwrap();
        let child = Command::new(&program).args(["-n", &(seconds + 1).to_string(), "127.0.0.1"]).stdout(process::Stdio::null()).spawn();
        (program, child.unwrap())
    }

    #[test]
    fn running_program_is_replaced_in_place() {
        let (program, mut child) = running_program(30);
        let original = fs::read(&program).unwrap();
        for version in ["новая версия", "ещё новее"] {
            if version == "ещё новее" {
                // Прежняя версия вышла, её файл от прошлого обновления не мешает следующему.
                child.kill().unwrap();
                child.wait().unwrap();
            } else {
                assert!(child.try_wait().unwrap().is_none(), "программа работает");
            }
            replace(&program, version.as_bytes()).unwrap();
            assert_eq!(fs::read_to_string(&program).unwrap(), version);
            assert!(!program.with_extension("new").exists());
        }
        assert_ne!(fs::read(program.with_extension("old")).unwrap(), original);
    }

    #[test]
    fn failed_replacement_keeps_the_program() {
        let (program, mut child) = running_program(0);
        child.wait().unwrap();
        let original = fs::read(&program).unwrap();
        // Папка на месте `.old`: переименовать прежнюю версию не получится.
        fs::create_dir(program.with_extension("old")).unwrap();
        assert!(replace(&program, b"new").is_err());
        assert_eq!(fs::read(&program).unwrap(), original);
        assert!(!program.with_extension("new").exists());
    }

    #[test]
    fn new_version_waits_for_the_previous_one() {
        let (_, mut child) = running_program(1);
        let started = Instant::now();
        wait_for_exit(child.id());
        assert!(started.elapsed() > Duration::from_millis(500) && child.try_wait().unwrap().is_some());
    }

    /// Качает настоящий файл из релиза: так проверяются переадресация GitHub и контрольная сумма.
    #[test]
    #[ignore = "обращается к GitHub"]
    fn github_file_is_downloaded_and_verified() {
        let json = get(RELEASES).unwrap().expect("у репозитория есть релизы");
        let releases: Vec<Release> = serde_json::from_slice(&json).unwrap();
        let asset = releases.into_iter().flat_map(|r| r.assets).find(|a| a.name.ends_with(".apk")).unwrap();
        let sha256 = asset.digest.unwrap().trim_start_matches("sha256:").to_owned();
        let mut update = Update { version: String::new(), notes: String::new(), url: asset.browser_download_url, sha256, size: asset.size };
        println!("{} байт, {}", download(&update).unwrap().len(), update.url);
        update.sha256 = "0".repeat(64);
        assert!(download(&update).is_err(), "подменённый файл не принимается");
    }
}
