use std::fmt::Display;

use chrono::{DateTime, Datelike, Local, TimeZone, Utc};
use chrono_tz::Tz;
use gpui::{AnyView, App, Window};

use crate::i18n::{fill, t};
use crate::time_zone;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// What the times a view shows are read against: the moment it draws, and the secondary
/// time zone while its clocks read differently from the device's.
#[derive(Clone, Copy, Debug)]
pub struct Times {
    pub now: DateTime<Utc>,
    secondary: Option<Tz>,
}

impl Times {
    pub fn current(cx: &App) -> Self {
        Self::new(Utc::now(), time_zone::secondary(cx))
    }

    pub fn new(now: DateTime<Utc>, secondary: Option<Tz>) -> Self {
        Self { now, secondary }
    }

    /// The secondary time zone, while it shows.
    pub fn secondary_zone(&self) -> Option<Tz> {
        self.secondary
    }

    /// A time as a list shows it on the device: `8 小时前`, `昨天 15:15`.
    pub fn relative(&self, seconds: i64) -> String {
        relative_time(seconds, self.now.with_timezone(&Local))
    }

    /// A time as a list shows it in the secondary zone, while that shows: `北京 今天 02:11`.
    pub fn secondary(&self, seconds: i64) -> Option<String> {
        let zone = self.secondary_zone()?;
        Some(fill(
            t().zone_time,
            &[
                ("city", &time_zone::city(zone)),
                ("time", &day_and_time(seconds, &zone, self.now)),
            ],
        ))
    }

    /// A date and time on the device, followed by the secondary zone's while that shows:
    /// `11月26日 13:11（北京 11月27日 02:11）`.
    pub fn absolute(&self, seconds: i64) -> String {
        let device = absolute_time(seconds, &Local, self.now);
        let Some(zone) = self.secondary_zone() else {
            return device;
        };
        let secondary = fill(
            t().zone_time,
            &[
                ("city", &time_zone::city(zone)),
                ("time", &absolute_time(seconds, &zone, self.now)),
            ],
        );
        fill(
            t().time_with_secondary,
            &[("time", &device), ("secondary", &secondary)],
        )
    }

    /// What hovering a time shows: its full date and time, and while the secondary zone
    /// shows, the same moment there too, each followed by the name of its zone.
    pub fn tooltip(&self, seconds: i64) -> String {
        let device_time = full_time(seconds, &Local);
        let Some(secondary) = self.secondary else {
            return device_time;
        };
        let line = |time: String, zone: Tz| {
            fill(
                t().time_with_zone,
                &[("time", &time), ("zone", &time_zone::name(zone))],
            )
        };
        format!(
            "{}\n{}",
            line(device_time, time_zone::device()),
            line(full_time(seconds, &secondary), secondary)
        )
    }

    /// A tooltip for `.tooltip(...)` that writes [`Times::tooltip`] once the pointer rests
    /// on the time, so that the rows of a list don't each write theirs as they draw.
    pub fn tooltip_view(self, seconds: i64) -> impl Fn(&mut Window, &mut App) -> AnyView {
        move |window, cx| ui::Tooltip::text(self.tooltip(seconds))(window, cx)
    }
}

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
    absolute_time(seconds, &Local, now.to_utc())
}

/// A time as it reads on the clocks of `zone`, the day named as people there name it at
/// `now`: `今天 02:11`, `昨天 04:15`, otherwise the date.
pub fn day_and_time<Z>(seconds: i64, zone: &Z, now: DateTime<Utc>) -> String
where
    Z: TimeZone,
    Z::Offset: Display,
{
    let Some(time) = zone.timestamp_opt(seconds, 0).single() else {
        return String::new();
    };
    let today = now.with_timezone(zone).date_naive();
    let clock = time.format("%H:%M").to_string();
    if time.date_naive() == today {
        return fill(t().today, &[("time", &clock)]);
    }
    if Some(time.date_naive()) == today.pred_opt() {
        return fill(t().yesterday, &[("time", &clock)]);
    }
    absolute_time(seconds, zone, now)
}

/// A full date and time in `zone`, without the year when it is the current one there.
pub fn absolute_time<Z>(seconds: i64, zone: &Z, now: DateTime<Utc>) -> String
where
    Z: TimeZone,
    Z::Offset: Display,
{
    let Some(time) = zone.timestamp_opt(seconds, 0).single() else {
        return String::new();
    };
    if time.year() == now.with_timezone(zone).year() {
        date(&time, t().date_this_year)
    } else {
        date(&time, t().date_other_year)
    }
}

/// A date and time in `zone` with its year, however long ago it was.
pub fn full_time<Z>(seconds: i64, zone: &Z) -> String
where
    Z: TimeZone,
    Z::Offset: Display,
{
    match zone.timestamp_opt(seconds, 0).single() {
        Some(time) => date(&time, t().date_other_year),
        None => String::new(),
    }
}

fn date<Z>(time: &DateTime<Z>, pattern: &str) -> String
where
    Z: TimeZone,
    Z::Offset: Display,
{
    let clock = time.format("%H:%M").to_string();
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
    use crate::i18n::{LANGUAGE_LOCK, Locale, set_locale};

    #[test]
    fn formats_recent_and_older_times() {
        let _language = LANGUAGE_LOCK.lock().unwrap();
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

    #[test]
    fn names_days_as_the_zone_does() {
        let _language = LANGUAGE_LOCK.lock().unwrap();
        set_locale(Locale::ZhCn);
        let beijing: Tz = "Asia/Shanghai".parse().unwrap();
        let new_york: Tz = "America/New_York".parse().unwrap();
        // 21:34 on Nov 26 in New York is 10:34 on Nov 27 in Beijing.
        let now = new_york
            .with_ymd_and_hms(2026, 11, 26, 21, 34, 0)
            .unwrap()
            .to_utc();
        let at = |d, h, min| {
            new_york
                .with_ymd_and_hms(2026, 11, d, h, min, 0)
                .unwrap()
                .timestamp()
        };
        assert_eq!(day_and_time(at(26, 13, 11), &new_york, now), "今天 13:11");
        assert_eq!(day_and_time(at(26, 13, 11), &beijing, now), "今天 02:11");
        assert_eq!(day_and_time(at(25, 15, 15), &new_york, now), "昨天 15:15");
        assert_eq!(day_and_time(at(25, 15, 15), &beijing, now), "昨天 04:15");
        assert_eq!(day_and_time(at(24, 11, 5), &beijing, now), "11月25日 00:05");
        assert_eq!(
            absolute_time(at(26, 13, 11), &beijing, now),
            "11月27日 02:11"
        );
        let new_year = new_york
            .with_ymd_and_hms(2026, 12, 31, 20, 0, 0)
            .unwrap()
            .to_utc();
        assert_eq!(
            absolute_time(new_year.timestamp(), &beijing, new_year),
            "1月1日 09:00"
        );
        assert_eq!(
            absolute_time(new_year.timestamp() - 86_400 * 400, &beijing, new_year),
            "2025年11月27日 09:00"
        );
        assert_eq!(full_time(at(26, 13, 11), &beijing), "2026年11月27日 02:11");
        set_locale(Locale::En);
        assert_eq!(day_and_time(at(26, 13, 11), &beijing, now), "Today 02:11");
        assert_eq!(full_time(at(26, 13, 11), &beijing), "Nov 27, 2026, 02:11");
        set_locale(Locale::ZhCn);
    }

    #[test]
    fn shows_the_secondary_zone_beside_the_device() {
        let _language = LANGUAGE_LOCK.lock().unwrap();
        set_locale(Locale::ZhCn);
        let beijing: Tz = "Asia/Shanghai".parse().unwrap();
        let now = beijing
            .with_ymd_and_hms(2026, 11, 27, 10, 34, 0)
            .unwrap()
            .to_utc();
        let commit = beijing
            .with_ymd_and_hms(2026, 11, 27, 2, 11, 0)
            .unwrap()
            .timestamp();
        let alone = Times::new(now, None);
        assert_eq!(alone.secondary(commit), None);
        assert_eq!(alone.absolute(commit), absolute_time(commit, &Local, now));
        assert_eq!(alone.tooltip(commit), full_time(commit, &Local));
        let travelling = Times::new(now, Some(beijing));
        assert_eq!(travelling.secondary(commit).unwrap(), "北京 今天 02:11");
        assert_eq!(
            travelling.absolute(commit),
            format!(
                "{}（北京 11月27日 02:11）",
                absolute_time(commit, &Local, now)
            )
        );
        let device = time_zone::name(time_zone::device());
        assert_eq!(
            travelling.tooltip(commit),
            format!(
                "{}（{device}）\n2026年11月27日 02:11（中国标准时间 - 北京）",
                full_time(commit, &Local)
            )
        );
    }
}
