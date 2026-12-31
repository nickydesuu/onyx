//! Time and date as the user wants to read them.

use shell_core::{config::Clock, lang};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::SYSTEMTIME,
        Globalization::{GetDateFormatEx, ENUM_DATE_FORMATS_FLAGS},
        System::SystemInformation::GetLocalTime,
    },
};

/// Time and date; empty the ones that are turned off.
pub fn read(c: &Clock) -> (String, String) {
    let t = unsafe { GetLocalTime() };
    (time(c, &t), date(&c.date, &t))
}

/// Milliseconds until the text changes, and whether a new minute starts then.
pub fn next(c: &Clock) -> (u32, bool) {
    wait(c.time && c.seconds, &unsafe { GetLocalTime() })
}

fn wait(seconds: bool, t: &SYSTEMTIME) -> (u32, bool) {
    // A bit late, never early.
    let left = 1000 - (t.wMilliseconds as u32).min(999) + 20;
    let more = 59 - (t.wSecond as u32).min(59);
    if seconds { (left, more == 0) } else { (left + more * 1000, true) }
}

/// The widest the time can be, so that the bar does not move all the time.
pub fn widest(c: &Clock) -> &'static str {
    match (c.time, c.seconds, c.hour12) {
        (false, ..) => "",
        (_, false, false) => "00:00",
        (_, true, false) => "00:00:00",
        (_, false, true) => "00:00 PM",
        (_, true, true) => "00:00:00 PM",
    }
}

/// How a date pattern looks today.
pub fn sample(pattern: &str) -> String {
    date(pattern, &unsafe { GetLocalTime() })
}

fn time(c: &Clock, t: &SYSTEMTIME) -> String {
    if !c.time {
        return String::new();
    }
    let mut text = if c.hour12 {
        format!("{}:{:02}", (t.wHour + 11) % 12 + 1, t.wMinute)
    } else {
        format!("{:02}:{:02}", t.wHour, t.wMinute)
    };
    if c.seconds {
        text += &format!(":{:02}", t.wSecond);
    }
    if c.hour12 {
        text += if t.wHour < 12 { " AM" } else { " PM" };
    }
    text
}

fn date(pattern: &str, t: &SYSTEMTIME) -> String {
    if pattern.trim().is_empty() {
        return String::new();
    }
    let locale = lang::locale().map(HSTRING::from);
    let locale = locale.as_ref().map_or(PCWSTR::null(), |l| PCWSTR(l.as_ptr()));
    let pattern: String = pattern.chars().take(40).collect();
    let mut buf = [0u16; 128];
    let n = unsafe {
        GetDateFormatEx(
            locale, ENUM_DATE_FORMATS_FLAGS(0), Some(t), &HSTRING::from(pattern), Some(&mut buf), PCWSTR::null(),
        )
    };
    String::from_utf16_lossy(&buf[..(n - 1).max(0) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u16, m: u16, s: u16) -> SYSTEMTIME {
        SYSTEMTIME { wYear: 2026, wMonth: 12, wDay: 31, wHour: h, wMinute: m, wSecond: s, ..Default::default() }
    }

    #[test]
    fn hours() {
        let mut c = Clock::default();
        assert_eq!(time(&c, &at(9, 5, 7)), "09:05");
        c.seconds = true;
        assert_eq!(time(&c, &at(15, 5, 7)), "15:05:07");
        c.hour12 = true;
        let all = [0, 11, 12, 23].map(|h| time(&c, &at(h, 5, 7)));
        assert_eq!(all, ["12:05:07 AM", "11:05:07 AM", "12:05:07 PM", "11:05:07 PM"]);
        c.time = false;
        assert_eq!((time(&c, &at(1, 1, 1)).as_str(), widest(&c)), ("", ""));
    }

    #[test]
    fn dates() {
        assert_eq!(date("dd/MM/yyyy", &at(0, 0, 0)), "31/12/2026");
        assert_eq!((date("", &at(0, 0, 0)), date("  ", &at(0, 0, 0))), (String::new(), String::new()));
        assert!(date(&"d ".repeat(500), &at(0, 0, 0)).starts_with("31 31"));
    }

    #[test]
    fn waits_for_the_next_change() {
        let t = SYSTEMTIME { wMilliseconds: 400, ..at(1, 1, 58) };
        assert_eq!((wait(false, &t), wait(true, &t)), ((1620, true), (620, false)));
        assert_eq!(wait(true, &at(1, 1, 59)), (1020, true));
    }
}