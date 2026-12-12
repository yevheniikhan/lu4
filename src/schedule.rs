//! Таймер перекладу: автоматична зупинка (через N хвилин або о певній годині)
//! і автоматичний запуск о певній годині (один раз, щодня або в робочі дні).
//! Тут лише чиста логіка без потоків і інтерфейсу, щоб її можна було перевірити тестами.
use crate::config::Settings;
use chrono::{Datelike, Duration, NaiveDateTime, NaiveTime, Weekday};

/// Наскільки можна запізнитися із запуском (комп'ютер спав, програма зависла), щоб усе ще запустити.
pub const START_GRACE_MIN: i64 = 10;
/// За скільки секунд до зупинки попередити в рядку стану.
pub const STOP_WARN_S: i64 = 60;

pub fn parse_hhmm(s: &str) -> Option<NaiveTime> {
    let s = s.trim();
    NaiveTime::parse_from_str(s, "%H:%M").ok().or_else(|| NaiveTime::parse_from_str(s, "%H.%M").ok())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Repeat {
    Once,
    Daily,
    Weekdays,
}

impl Repeat {
    pub fn from_code(s: &str) -> Self {
        match s {
            "daily" => Repeat::Daily,
            "weekdays" => Repeat::Weekdays,
            _ => Repeat::Once,
        }
    }
    fn allows(self, d: Weekday) -> bool {
        self != Repeat::Weekdays || !matches!(d, Weekday::Sat | Weekday::Sun)
    }
}

/// Найближчий момент `at`, строго пізніший за `after`, з урахуванням днів повтору.
pub fn next_at(after: NaiveDateTime, at: NaiveTime, rep: Repeat) -> NaiveDateTime {
    let mut d = after.date();
    loop {
        let c = d.and_time(at);
        if c > after && rep.allows(d.weekday()) {
            return c;
        }
        d = d.succ_opt().expect("date overflow");
    }
}

/// Коли зупинити сесію, що почалася в `origin` (None, якщо автозупинку вимкнено або час задано неправильно).
pub fn stop_deadline(origin: NaiveDateTime, s: &Settings) -> Option<NaiveDateTime> {
    if !s.timer_stop_enabled {
        return None;
    }
    if s.timer_stop_mode == "at" {
        parse_hhmm(&s.timer_stop_at).map(|t| next_at(origin, t, Repeat::Daily))
    } else {
        Some(origin + Duration::minutes(s.timer_stop_after_min.max(1) as i64))
    }
}

/// Наступний автоматичний запуск після `now` (None, якщо вимкнено або час задано неправильно).
pub fn next_start(now: NaiveDateTime, s: &Settings) -> Option<NaiveDateTime> {
    if !s.timer_start_enabled {
        return None;
    }
    parse_hhmm(&s.timer_start_at).map(|t| next_at(now, t, Repeat::from_code(&s.timer_start_repeat)))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Due {
    NotYet,
    Fire,
    /// Запуск пропущено (запізнення більше за START_GRACE_MIN), переходимо до наступного.
    Missed,
}

pub fn start_due(armed: NaiveDateTime, now: NaiveDateTime) -> Due {
    if now < armed {
        Due::NotYet
    } else if now - armed <= Duration::minutes(START_GRACE_MIN) {
        Due::Fire
    } else {
        Due::Missed
    }
}

/// Залишок до моменту у вигляді «1:02:03» або «2:03».
pub fn fmt_left(secs: i64) -> String {
    let s = secs.max(0);
    let (h, m, sec) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m}:{sec:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn dt(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, mo, d).unwrap().and_hms_opt(h, mi, 0).unwrap()
    }

    #[test]
    fn parses_times() {
        assert_eq!(parse_hhmm(" 9:05 "), NaiveTime::from_hms_opt(9, 5, 0));
        assert_eq!(parse_hhmm("18.30"), NaiveTime::from_hms_opt(18, 30, 0));
        assert!(parse_hhmm("25:00").is_none() && parse_hhmm("").is_none() && parse_hhmm("abc").is_none());
    }

    #[test]
    fn next_occurrence_respects_repeat() {
        let nine = NaiveTime::from_hms_opt(9, 0, 0).unwrap();
        // пт 11.12.2026 08:00 → того ж дня
        assert_eq!(next_at(dt(2026, 12, 11, 8, 0), nine, Repeat::Once), dt(2026, 12, 11, 9, 0));
        // пт 10:00 → щодня: сб; робочі дні: пн
        assert_eq!(next_at(dt(2026, 12, 11, 10, 0), nine, Repeat::Daily), dt(2026, 12, 12, 9, 0));
        assert_eq!(next_at(dt(2026, 12, 11, 10, 0), nine, Repeat::Weekdays), dt(2026, 12, 14, 9, 0));
        // рівно о 9:00 — вже наступний
        assert_eq!(next_at(dt(2026, 12, 11, 9, 0), nine, Repeat::Daily), dt(2026, 12, 12, 9, 0));
    }

    #[test]
    fn stop_deadline_modes() {
        let mut s = Settings::default();
        let o = dt(2026, 12, 12, 23, 30);
        assert_eq!(stop_deadline(o, &s), None);
        s.timer_stop_enabled = true;
        s.timer_stop_mode = "after".into();
        s.timer_stop_after_min = 90;
        assert_eq!(stop_deadline(o, &s), Some(dt(2026, 12, 13, 1, 0)));
        s.timer_stop_mode = "at".into();
        s.timer_stop_at = "00:15".into();
        assert_eq!(stop_deadline(o, &s), Some(dt(2026, 12, 13, 0, 15)), "через північ");
        s.timer_stop_at = "23:45".into();
        assert_eq!(stop_deadline(o, &s), Some(dt(2026, 12, 12, 23, 45)));
        s.timer_stop_at = "oops".into();
        assert_eq!(stop_deadline(o, &s), None);
    }

    #[test]
    fn start_window() {
        let a = dt(2026, 12, 14, 9, 0);
        assert_eq!(start_due(a, dt(2026, 12, 14, 8, 59)), Due::NotYet);
        assert_eq!(start_due(a, dt(2026, 12, 14, 9, 0)), Due::Fire);
        assert_eq!(start_due(a, dt(2026, 12, 14, 9, 10)), Due::Fire);
        assert_eq!(start_due(a, dt(2026, 12, 14, 9, 11)), Due::Missed);
        let mut s = Settings::default();
        assert_eq!(next_start(dt(2026, 12, 12, 10, 0), &s), None);
        s.timer_start_enabled = true;
        s.timer_start_at = "09:00".into();
        s.timer_start_repeat = "weekdays".into();
        assert_eq!(next_start(dt(2026, 12, 12, 10, 0), &s), Some(a));
    }

    #[test]
    fn formats_left() {
        assert_eq!(fmt_left(65), "1:05");
        assert_eq!(fmt_left(3725), "1:02:05");
        assert_eq!(fmt_left(-3), "0:00");
    }
}
