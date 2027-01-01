//! Команды компьютеру: блокировка, перезагрузка, выключение. Повтор с тем же идентификатором запроса не выполняется.

use serde::Serialize;
use std::{
    collections::HashMap,
    mem::size_of,
    time::{Duration, Instant},
};
use tokio::{sync::Mutex, task::spawn_blocking};
use windows::{
    Win32::{
        Foundation::{ERROR_SUCCESS, GetLastError, HANDLE},
        Security::{
            AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES,
            TOKEN_PRIVILEGES, TOKEN_QUERY,
        },
        System::{
            RemoteDesktop::{WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx},
            Shutdown::{EWX_POWEROFF, EWX_REBOOT, EXIT_WINDOWS_FLAGS, ExitWindowsEx, LockWorkStation, SHTDN_REASON_MAJOR_APPLICATION},
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    },
    core::{Owned, PWSTR},
};

#[derive(Clone, Serialize)]
pub struct Outcome {
    pub success: bool,
    pub message: String,
    pub errors: Vec<String>,
}

impl Outcome {
    pub fn done(message: &str) -> Self {
        Self { success: true, message: message.into(), errors: Vec::new() }
    }

    pub fn failed(message: &str) -> Self {
        Self { success: false, message: message.into(), errors: Vec::new() }
    }
}

/// Выполняет команды строго по очереди и десять минут помнит результат каждого запроса.
#[derive(Default)]
pub struct Commands {
    completed: Mutex<HashMap<String, (Instant, Outcome)>>,
}

impl Commands {
    pub async fn run(&self, request: String, action: impl FnOnce() -> Outcome + Send + 'static) -> Outcome {
        let mut completed = self.completed.lock().await;
        completed.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(600));
        if let Some((_, outcome)) = completed.get(&request) {
            return outcome.clone();
        }
        let outcome = spawn_blocking(action).await.unwrap_or_else(|_| Outcome::failed("Внутренняя ошибка при выполнении команды."));
        completed.insert(request, (Instant::now(), outcome.clone()));
        outcome
    }
}

pub fn lock() -> Outcome {
    if is_locked() == Some(true) {
        return Outcome::failed("Компьютер уже заблокирован.");
    }
    match unsafe { LockWorkStation() } {
        Ok(()) => Outcome::done("Сеанс заблокирован."),
        Err(_) => Outcome::failed("Windows отклонила блокировку."),
    }
}

pub fn reboot() -> Outcome {
    exit_windows(EWX_REBOOT, "Перезагрузка начата.", "Недостаточно прав для перезагрузки.", "Windows отклонила перезагрузку.")
}

pub fn shutdown() -> Outcome {
    exit_windows(EWX_POWEROFF, "Выключение начато.", "Недостаточно прав для выключения.", "Windows отклонила выключение.")
}

fn exit_windows(flags: EXIT_WINDOWS_FLAGS, done: &str, denied: &str, refused: &str) -> Outcome {
    if enable_shutdown_privilege().is_err() {
        return Outcome::failed(denied);
    }
    match unsafe { ExitWindowsEx(flags, SHTDN_REASON_MAJOR_APPLICATION) } {
        Ok(()) => Outcome::done(done),
        Err(_) => Outcome::failed(refused),
    }
}

fn enable_shutdown_privilege() -> windows::core::Result<()> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token)?;
        let token = Owned::new(token);
        let mut privileges =
            TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Attributes: SE_PRIVILEGE_ENABLED, ..Default::default() }] };
        LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut privileges.Privileges[0].Luid)?;
        AdjustTokenPrivileges(*token, false, Some(&privileges), 0, None, None)?;
        // Функция успешна и тогда, когда привилегии нет: об этом говорит только код последней ошибки.
        match GetLastError() {
            ERROR_SUCCESS => Ok(()),
            error => Err(error.into()),
        }
    }
}

/// Заблокирован ли текущий сеанс; `None`, если Windows не сообщила.
pub fn is_locked() -> Option<bool> {
    const LOCKED: i32 = 0;
    const UNLOCKED: i32 = 1;
    let (mut buffer, mut size) = (PWSTR::null(), 0);
    unsafe {
        WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut buffer, &mut size).ok()?;
        let info = buffer.0.cast::<WTSINFOEXW>();
        let flags = (size as usize >= size_of::<WTSINFOEXW>() && (*info).Level == 1).then(|| (*info).Data.WTSInfoExLevel1.SessionFlags);
        WTSFreeMemory(buffer.0.cast());
        match flags? {
            LOCKED => Some(true),
            UNLOCKED => Some(false),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    };

    #[tokio::test]
    async fn repeated_request_runs_once() {
        let (commands, calls) = (Commands::default(), Arc::new(AtomicU32::new(0)));
        for _ in 0..5 {
            let calls = calls.clone();
            let outcome = commands.run("тот же запрос".into(), move || {
                calls.fetch_add(1, Ordering::SeqCst);
                Outcome::done("ok")
            });
            assert!(outcome.await.success);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn session_state_is_readable() {
        assert!(is_locked().is_some());
    }
}
