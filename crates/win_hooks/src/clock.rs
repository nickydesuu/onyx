//! Time and date as the user wants to read them.

use shell_core::{config::Clock, lang};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::SYSTEMTIME,
        Globalization::{GetDateFormatEx, GetLocaleInfoEx, ENUM_DATE_FORMATS_FLAGS, LOCALE_IFIRSTDAYOFWEEK},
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

/// Hours, minutes and seconds.
pub fn hands() -> (u32, u32, u32) {
    let t = unsafe { GetLocalTime() };
    (t.wHour as u32, t.wMinute as u32, t.wSecond as u32)
}

/// Days from today to a date such as "2027-12-31"; negative if it is over.
pub fn days_until(date: &str) -> Option<i64> {
    let t = unsafe { GetLocalTime() };
    let (y, m, d) = parts(date)?;
    Some(day_number(y, m, d) - day_number(t.wYear as i64, t.wMonth as i64, t.wDay as i64))
}

fn parts(date: &str) -> Option<(i64, i64, i64)> {
    let n: Vec<i64> = date.trim().split('-').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [y, m, d] = n[..] else { return None };
    let real = (1..=9999).contains(&y) && (1..=12).contains(&m) && (1..=days_in(y as u32, m as u32) as i64).contains(&d);
    real.then_some((y, m, d))
}

/// Counted from some day long ago.
fn day_number(y: i64, m: i64, d: i64) -> i64 {
    // Years that start in March leave the odd day of February for the end.
    let (y, m) = if m < 3 { (y - 1, m + 9) } else { (y, m - 3) };
    y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d
}

/// Short name of the day of the week of a date.
pub fn weekday(date_text: &str) -> String {
    let Some((y, m, d)) = parts(date_text) else { return String::new() };
    let t = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, ..Default::default() };
    date("ddd", &t).trim_end_matches('.').to_string()
}

fn days_in(year: u32, month: u32) -> u32 {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 => 28 + leap as u32,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The current month, to draw a calendar.
#[derive(Debug, PartialEq)]
pub struct Month {
    /// "diciembre de 2026"
    pub title: String,
    /// Column of day 1, from 0.
    pub first: u32,
    pub days: u32,
    pub today: u32,
    /// Two letters for each day of the week, in the user's order.
    pub heads: [String; 7],
}

pub fn month() -> Month {
    let mut text = [0u16; 8];
    // "0" is Monday and "6", Sunday.
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut text)) };
    let start = if n > 0 { (text[0] as u32).wrapping_sub('0' as u32) % 7 } else { 0 };
    month_of(&unsafe { GetLocalTime() }, start)
}

fn month_of(t: &SYSTEMTIME, start: u32) -> Month {
    let days = days_in(t.wYear as u32, t.wMonth as u32);
    // Windows counts from Sunday; from here on, 0 is Monday.
    let today = (t.wDayOfWeek as u32 + 6) % 7;
    let first = (today + 35 - (t.wDay as u32 - 1)) % 7;
    let heads = std::array::from_fn(|i| {
        // 1 January 2024 was a Monday.
        let day = SYSTEMTIME { wYear: 2024, wMonth: 1, wDay: ((i as u32 + start) % 7 + 1) as u16, ..Default::default() };
        date("ddd", &day).chars().filter(|c| c.is_alphabetic()).take(2).collect()
    });
    Month { title: date("MMMM yyyy", t), first: (first + 7 - start) % 7, days, today: t.wDay as u32, heads }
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
    fn days_between_dates() {
        let n = |t: &str| parts(t).map(|(y, m, d)| day_number(y, m, d));
        assert_eq!(n("2027-01-01").unwrap() - n("2026-12-31").unwrap(), 1);
        assert_eq!(n("2028-03-01").unwrap() - n("2028-02-28").unwrap(), 2);
        assert_eq!(n("2027-12-31").unwrap() - n("2026-12-31").unwrap(), 365);
        for bad in ["", "2027", "2027-13-01", "2027-02-29", "a-b-c", "31-12-2027"] {
            assert_eq!(n(bad), None, "{bad}");
        }
        assert_eq!(weekday("2026-12-28"), weekday("2024-01-01"));
        let t = unsafe { GetLocalTime() };
        assert_eq!(days_until(&format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay)), Some(0));
    }

    #[test]
    fn calendar() {
        // Thursday, 31 December 2026: the month began on a Tuesday.
        let t = SYSTEMTIME { wDayOfWeek: 4, ..at(0, 0, 0) };
        let m = month_of(&t, 0);
        assert_eq!((m.first, m.days, m.today), (1, 31, 31));
        assert_eq!(month_of(&t, 6).first, 2, "weeks from Sunday");
        assert_eq!(month_of(&t, 6).heads[1], m.heads[0]);
        let days = |y, mo| month_of(&SYSTEMTIME { wYear: y, wMonth: mo, wDay: 1, ..Default::default() }, 0).days;
        assert_eq!([days(2024, 2), days(2026, 2), days(2100, 2), days(2026, 4)], [29, 28, 28, 30]);
    }

    #[test]
    fn waits_for_the_next_change() {
        let t = SYSTEMTIME { wMilliseconds: 400, ..at(1, 1, 58) };
        assert_eq!((wait(false, &t), wait(true, &t)), ((1620, true), (620, false)));
        assert_eq!(wait(true, &at(1, 1, 59)), (1020, true));
    }
}