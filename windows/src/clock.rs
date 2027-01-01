//! Даты: ISO 8601 в UTC для хранения и JSON, местное время для интерфейса.

use windows::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::{
        SystemInformation::{GetLocalTime, GetSystemTime},
        Time::{SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime},
    },
};

pub fn now_iso() -> String {
    let t = unsafe { GetSystemTime() };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}+00:00", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
}

/// «сегодня в 21:54», «вчера в 0:43» или «19.12.2026 в 21:25».
pub fn describe(iso: &str) -> Option<String> {
    let number = |from: usize, to: usize| iso.get(from..to)?.parse::<u16>().ok();
    let utc = SYSTEMTIME {
        wYear: number(0, 4)?,
        wMonth: number(5, 7)?,
        wDay: number(8, 10)?,
        wHour: number(11, 13)?,
        wMinute: number(14, 16)?,
        ..Default::default()
    };
    let mut local = SYSTEMTIME::default();
    unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) }.ok()?;
    let day = match day_index(unsafe { GetLocalTime() })?.checked_sub(day_index(local)?) {
        Some(0) => "сегодня".into(),
        Some(1) => "вчера".into(),
        _ => format!("{:02}.{:02}.{}", local.wDay, local.wMonth, local.wYear),
    };
    Some(format!("{day} в {}:{:02}", local.wHour, local.wMinute))
}

fn day_index(time: SYSTEMTIME) -> Option<u64> {
    let midnight = SYSTEMTIME { wYear: time.wYear, wMonth: time.wMonth, wDay: time.wDay, ..Default::default() };
    let mut file_time = FILETIME::default();
    unsafe { SystemTimeToFileTime(&midnight, &mut file_time) }.ok()?;
    Some(ticks(file_time) / 864_000_000_000)
}

/// Интервалы по 100 нс, в которых Windows считает и даты, и длительности.
pub fn ticks(time: FILETIME) -> u64 {
    (time.dwHighDateTime as u64) << 32 | time.dwLowDateTime as u64
}
