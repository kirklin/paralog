use chrono::{DateTime, Datelike, Local, TimeZone};

use crate::i18n::{fill, t};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A commit time as people read it in a list: how long ago when recent, otherwise the date.
pub fn relative_time(seconds: i64, now: DateTime<Local>) -> String {
    let Some(time) = Local.timestamp_opt(seconds, 0).single() else {
        return String::new();
    };
    let elapsed = now.signed_duration_since(time);
    let strings = t();
    if elapsed.num_seconds() < 60 && elapsed.num_seconds() >= 0 {
        return strings.just_now.to_owned();
    }
    if elapsed.num_minutes() < 60 && elapsed.num_minutes() > 0 {
        return fill(strings.minutes_ago, &[("count", &elapsed.num_minutes())]);
    }
    if time.date_naive() == now.date_naive() && elapsed.num_hours() >= 1 {
        return fill(strings.hours_ago, &[("count", &elapsed.num_hours())]);
    }
    let clock = time.format("%H:%M").to_string();
    if Some(time.date_naive()) == now.date_naive().pred_opt() {
        return fill(strings.yesterday, &[("time", &clock)]);
    }
    absolute_time(seconds, now)
}

/// A full date and time, without the year when it is the current one.
pub fn absolute_time(seconds: i64, now: DateTime<Local>) -> String {
    let Some(time) = Local.timestamp_opt(seconds, 0).single() else {
        return String::new();
    };
    let clock = time.format("%H:%M").to_string();
    let pattern = if time.year() == now.year() {
        t().date_this_year
    } else {
        t().date_other_year
    };
    fill(
        pattern,
        &[
            ("year", &time.year()),
            ("month", &time.month()),
            ("month_name", &MONTHS[time.month0() as usize]),
            ("day", &time.day()),
            ("time", &clock),
        ],
    )
}

/// The first `length` hex digits of an object id.
pub fn short_hash(id: &vcs::ObjectId, length: usize) -> String {
    let mut hex = id.to_hex().to_string();
    hex.truncate(length);
    hex
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, set_locale};

    #[test]
    fn formats_recent_and_older_times() {
        set_locale(Locale::ZhCn);
        let now = Local.with_ymd_and_hms(2026, 11, 19, 15, 30, 0).unwrap();
        let at = |y, m, d, h, min| {
            Local
                .with_ymd_and_hms(y, m, d, h, min, 0)
                .unwrap()
                .timestamp()
        };
        assert_eq!(relative_time(now.timestamp() - 20, now), "刚刚");
        assert_eq!(relative_time(at(2026, 11, 19, 15, 21), now), "9 分钟前");
        assert_eq!(relative_time(at(2026, 11, 19, 10, 5), now), "5 小时前");
        assert_eq!(relative_time(at(2026, 11, 18, 22, 38), now), "昨天 22:38");
        assert_eq!(
            relative_time(at(2026, 11, 17, 23, 58), now),
            "11月17日 23:58"
        );
        assert_eq!(
            relative_time(at(2025, 3, 5, 9, 1), now),
            "2025年3月5日 09:01"
        );
        set_locale(Locale::En);
        assert_eq!(
            relative_time(at(2026, 11, 17, 23, 58), now),
            "Nov 17, 23:58"
        );
        set_locale(Locale::ZhCn);
    }
}
