//! A plain calendar date: no time, no zone, no clock.

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub(super) const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// A day in the Gregorian calendar, without a time or a time zone. The host
/// decides which day an instant falls on, and which day is today.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarDate(i32);

impl CalendarDate {
    /// The date, or `None` when the month or day does not exist. Years run
    /// from 1 to 9999.
    pub fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        let valid = (1..=9999).contains(&year)
            && (1..=12).contains(&month)
            && (1..=days_in(year, month)).contains(&day);
        valid.then(|| Self(days_from_civil(year, month, day)))
    }
    /// Year, month (1 to 12) and day of the month.
    pub fn ymd(self) -> (i32, u32, u32) {
        // Howard Hinnant's `civil_from_days`, with day 0 at 1970-01-01.
        let z = self.0 + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i32::from(month <= 2);
        (year, month as u32, day as u32)
    }
    /// Days since Sunday, `0` to `6`.
    pub fn weekday(self) -> usize {
        (self.0 + 4).rem_euclid(7) as usize
    }
    /// The date `days` later, or earlier when negative.
    pub fn add_days(self, days: i32) -> Self {
        Self(self.0.saturating_add(days))
    }
    /// The same day `months` later, or that month's last day when it is shorter.
    pub fn add_months(self, months: i32) -> Self {
        let (year, month, day) = self.ymd();
        let count = year * 12 + month as i32 - 1 + months;
        let (year, month) = (count.div_euclid(12), count.rem_euclid(12) as u32 + 1);
        Self(days_from_civil(year, month, day.min(days_in(year, month))))
    }
    /// The first day of this date's month.
    pub fn month_start(self) -> Self {
        self.add_days(1 - self.ymd().2 as i32)
    }
    /// The Sunday on or before this date.
    pub fn week_start(self) -> Self {
        self.add_days(-(self.weekday() as i32))
    }
    /// Whole days from `earlier` to this date; negative when it is later.
    pub fn days_since(self, earlier: Self) -> i32 {
        self.0 - earlier.0
    }
    /// Spoken form, such as "Thursday, December 3, 2026".
    pub fn long_name(self) -> String {
        let (year, month, day) = self.ymd();
        format!(
            "{}, {} {day}, {year}",
            WEEKDAYS[self.weekday()],
            MONTHS[month as usize - 1]
        )
    }
}

fn days_in(year: i32, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i32 {
    let y = year - i32::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month as i32 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day as i32 - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    fn date(y: i32, m: u32, d: u32) -> CalendarDate {
        CalendarDate::new(y, m, d).unwrap()
    }
    #[test]
    fn dates_round_trip_and_know_their_weekday() {
        assert_eq!(date(1970, 1, 1), CalendarDate(0));
        assert_eq!(date(2026, 12, 3).long_name(), "Thursday, December 3, 2026");
        for day in -800_000..800_000 {
            let (y, m, d) = CalendarDate(day).ymd();
            assert_eq!(days_from_civil(y, m, d), day);
        }
        assert_eq!(CalendarDate::new(2026, 2, 29), None);
        assert_eq!(CalendarDate::new(2026, 13, 1), None);
    }
    #[test]
    fn months_clamp_to_their_last_day() {
        assert_eq!(date(2024, 1, 31).add_months(1), date(2024, 2, 29));
        assert_eq!(date(2026, 1, 31).add_months(-1), date(2025, 12, 31));
        assert_eq!(date(2026, 12, 3).month_start(), date(2026, 12, 1));
        assert_eq!(date(2026, 12, 1).week_start(), date(2026, 11, 29));
    }
}
