//! Cron expressions as Cloudflare reads them: five fields in UTC, with weekdays 1 to 7 from Sunday, names for
//! months and weekdays, and `L`, `W` and `#` for days. When both day fields are limited, either one is enough.

const MINUTE: i64 = 60_000;
const DAY: i64 = 1440;
/// The calendar repeats after this many days, so a search this long sees every day there is.
const ALL_DAYS: i64 = 146_097;

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

struct Field {
    name: &'static str,
    first: u32,
    last: u32,
    names: &'static [&'static str],
}

impl Field {
    fn value(&self, text: &str) -> Result<u32, String> {
        let named = self.names.iter().position(|n| text.eq_ignore_ascii_case(n)).map(|i| self.first + i as u32);
        match named.or_else(|| digits(text)) {
            Some(v) if (self.first..=self.last).contains(&v) => Ok(v),
            _ => Err(format!("{text} isn't {} {} from {} to {}", if self.name == "hour" { "an" } else { "a" }, self.name, self.first, self.last)),
        }
    }

    /// Values, ranges and steps, as one bit for each value.
    fn list(&self, text: &str) -> Result<u64, String> {
        let mut all = 0;
        for item in text.split(',') {
            let bad = |why: &str| Err(format!("{item}, for the {}, {why}", self.name));
            let (range, step) = item.split_once('/').map_or((item, None), |(r, s)| (r, Some(s)));
            if range == "*" && item.len() < text.len() {
                return bad("can't be in a list with others");
            }
            let every = match step.map(digits) {
                None => 1,
                Some(Some(n)) if n >= 1 && n <= self.last - self.first => n,
                Some(_) => return bad("has a step that doesn't fit"),
            };
            let (from, to) = match range.split_once('-') {
                None if range == "*" => (self.first, self.last),
                None => {
                    let from = self.value(range)?;
                    (from, if step.is_some() { self.last } else { from })
                }
                Some((from, to)) => (self.value(from)?, self.value(to)?),
            };
            if from > to {
                return bad("goes backwards");
            }
            (from..=to).step_by(every as usize).for_each(|v| all |= 1 << v);
        }
        Ok(all)
    }
}

fn digits(text: &str) -> Option<u32> {
    (!text.is_empty() && text.len() <= 4 && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok())?
}

const fn field(name: &'static str, first: u32, last: u32, names: &'static [&'static str]) -> Field {
    Field { name, first, last, names }
}

/// A rule for the day of the month.
#[derive(Debug, Clone, PartialEq)]
enum OfMonth {
    Any,
    In(u64),
    /// This many days before the last, or the weekday nearest to that.
    FromLast(i64),
    WeekdayFromLast(i64),
    WeekdayNearest(i64),
}

/// A rule for the day of the week, with Sunday as 0.
#[derive(Debug, Clone, PartialEq)]
enum OfWeek {
    Any,
    In(u64),
    Last(i64),
    Nth(i64, i64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cron {
    minutes: u64,
    hours: u64,
    months: u64,
    of_month: OfMonth,
    of_week: OfWeek,
}

struct Day {
    month: u32,
    day: i64,
    /// Sunday is 0.
    weekday: i64,
    /// The last day of its month.
    last: i64,
}

impl Day {
    /// A day counted from 1970.
    fn at(days: i64) -> Self {
        // Years that start in March have their extra day at the end.
        let (era, doe) = ((days + 719_468).div_euclid(146_097), (days + 719_468).rem_euclid(146_097));
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = yoe + era * 400 + i64::from(month <= 2);
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let last = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        Self { month, day: doy - (153 * mp + 2) / 5 + 1, weekday: (days + 4).rem_euclid(7), last }
    }

    /// Whether this is the weekday nearest to a day of its month, without leaving the month.
    fn is_weekday_nearest(&self, day: i64) -> bool {
        if day < 1 || day > self.last || self.weekday == 0 || self.weekday == 6 {
            return false;
        }
        let of = (self.weekday + day - self.day).rem_euclid(7);
        let nearest = match of {
            6 if day == 1 => 3,
            6 => day - 1,
            0 if day == self.last => day - 2,
            0 => day + 1,
            _ => day,
        };
        self.day == nearest
    }
}

impl Cron {
    pub fn parse(text: &str) -> Result<Self, String> {
        let parts: Vec<_> = text.split_whitespace().collect();
        let [minute, hour, of_month, month, of_week] = parts[..] else {
            return Err("give five fields: minute, hour, day of the month, month and weekday, like 0 * * * * for every hour".into());
        };
        let cron = Self {
            minutes: field("minute", 0, 59, &[]).list(minute)?,
            hours: field("hour", 0, 23, &[]).list(hour)?,
            months: field("month", 1, 12, &MONTHS).list(month)?,
            of_month: of_month_rule(of_month)?,
            of_week: of_week_rule(of_week)?,
        };
        if cron.next(0).is_none() {
            return Err("there is no such day".into());
        }
        Ok(cron)
    }

    fn on(&self, days: i64) -> bool {
        let d = Day::at(days);
        if self.months & (1 << d.month) == 0 {
            return false;
        }
        let of_month = match self.of_month {
            OfMonth::Any => None,
            OfMonth::In(all) => Some(all & (1 << d.day) != 0),
            OfMonth::FromLast(n) => Some(d.day == d.last - n),
            OfMonth::WeekdayFromLast(n) => Some(d.is_weekday_nearest(d.last - n)),
            OfMonth::WeekdayNearest(day) => Some(d.is_weekday_nearest(day)),
        };
        let of_week = match self.of_week {
            OfWeek::Any => None,
            OfWeek::In(all) => Some(all & (1 << (d.weekday + 1)) != 0),
            OfWeek::Last(w) => Some(d.weekday == w && d.day + 7 > d.last),
            OfWeek::Nth(w, n) => Some(d.weekday == w && (d.day - 1) / 7 + 1 == n),
        };
        match (of_month, of_week) {
            (Some(a), Some(b)) => a || b,
            (a, b) => a.or(b).unwrap_or(true),
        }
    }

    fn in_day(&self, minute: i64) -> bool {
        self.hours & (1 << (minute / 60)) != 0 && self.minutes & (1 << (minute % 60)) != 0
    }

    /// The first time after this one, both in milliseconds since 1970.
    pub fn next(&self, after: i64) -> Option<i64> {
        let start = after.div_euclid(MINUTE) + 1;
        let (today, mut minute) = (start.div_euclid(DAY), start.rem_euclid(DAY));
        for day in today..=today + ALL_DAYS {
            if self.on(day)
                && let Some(at) = (minute..DAY).find(|m| self.in_day(*m))
            {
                return Some((day * DAY + at) * MINUTE);
            }
            minute = 0;
        }
        None
    }

    /// The last time up to and including this one.
    pub fn last(&self, until: i64) -> Option<i64> {
        let start = until.div_euclid(MINUTE);
        let (today, mut minute) = (start.div_euclid(DAY), start.rem_euclid(DAY));
        for day in (today - ALL_DAYS..=today).rev() {
            if self.on(day)
                && let Some(at) = (0..=minute).rev().find(|m| self.in_day(*m))
            {
                return Some((day * DAY + at) * MINUTE);
            }
            minute = DAY - 1;
        }
        None
    }
}

fn of_month_rule(text: &str) -> Result<OfMonth, String> {
    let days = field("day of the month", 1, 31, &[]);
    Ok(match text {
        "*" => OfMonth::Any,
        "L" => OfMonth::FromLast(0),
        "LW" => OfMonth::WeekdayFromLast(0),
        _ => {
            if let Some(n) = text.strip_prefix("L-") {
                let (n, weekday) = n.strip_suffix('W').map_or((n, false), |n| (n, true));
                let n = digits(n).filter(|n| (1..=30).contains(n)).ok_or_else(|| format!("{text}, for the day of the month, needs a number up to 30 after L-"))?;
                if weekday { OfMonth::WeekdayFromLast(n.into()) } else { OfMonth::FromLast(n.into()) }
            } else if let Some(day) = text.strip_suffix('W') {
                OfMonth::WeekdayNearest(days.value(day)?.into())
            } else {
                OfMonth::In(days.list(text)?)
            }
        }
    })
}

fn of_week_rule(text: &str) -> Result<OfWeek, String> {
    let days = field("weekday", 1, 7, &WEEKDAYS);
    Ok(match text {
        "*" => OfWeek::Any,
        // The seventh day.
        "L" => OfWeek::In(1 << 7),
        _ => {
            if let Some((day, n)) = text.split_once('#') {
                let n = digits(n).filter(|n| (1..=5).contains(n)).ok_or_else(|| format!("{text}, for the weekday, needs a number from 1 to 5 after #"))?;
                OfWeek::Nth(i64::from(days.value(day)?) - 1, n.into())
            } else if let Some(day) = text.strip_suffix('L') {
                OfWeek::Last(i64::from(days.value(day)?) - 1)
            } else {
                OfWeek::In(days.list(text)?)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A time as milliseconds, from its day since 1970 and its clock.
    fn at(day: i64, hour: i64, minute: i64) -> i64 {
        ((day * 24 + hour) * 60 + minute) * MINUTE
    }
    /// Friday, January 1, 2027.
    const FRIDAY: i64 = 20_819;

    #[test]
    fn a_day_knows_its_date() {
        for (days, expected) in [(0, (1, 1, 4, 31)), (FRIDAY, (1, 1, 5, 31)), (11_016, (2, 29, 2, 29)), (-1, (12, 31, 3, 31))] {
            let d = Day::at(days);
            assert_eq!((d.month, d.day, d.weekday, d.last), expected, "day {days}");
        }
    }

    #[test]
    fn times_follow_the_expression() {
        let noon = at(FRIDAY, 12, 0);
        for (text, expected) in [
            ("* * * * *", at(FRIDAY, 12, 1)),
            ("0 * * * *", at(FRIDAY, 13, 0)),
            ("*/25 * * * *", at(FRIDAY, 12, 25)),
            ("50/5 * * * *", at(FRIDAY, 12, 50)),
            ("0 3 * * *", at(FRIDAY + 1, 3, 0)),
            // Weekdays count from Sunday as 1, so 2 to 6 is Monday to Friday.
            ("0 7 * * 2-6", at(FRIDAY + 3, 7, 0)),
            ("0 7 * * mon-FRI", at(FRIDAY + 3, 7, 0)),
            ("0 0 1 feb *", at(FRIDAY + 31, 0, 0)),
            ("0 0 L * *", at(FRIDAY + 30, 0, 0)),
            ("0 0 LW * *", at(FRIDAY + 28, 0, 0)),
            ("0 0 L-2 * *", at(FRIDAY + 28, 0, 0)),
            ("0 0 2W * *", at(FRIDAY + 32, 0, 0)),
            ("0 0 * * 6L", at(FRIDAY + 28, 0, 0)),
            ("0 0 * * tue#2", at(FRIDAY + 11, 0, 0)),
            // Either day field is enough.
            ("0 0 20 * 3", at(FRIDAY + 4, 0, 0)),
            ("0 0 29 2 *", at(FRIDAY + 424, 0, 0)),
        ] {
            let cron = Cron::parse(text).unwrap();
            let next = cron.next(noon).unwrap();
            assert_eq!(next, expected, "{text}: {} days on", (next - noon) as f64 / 86_400_000.0);
            assert_eq!(cron.last(next), Some(next), "{text}");
            assert!(cron.last(next - 1).unwrap() < next && cron.next(cron.last(next - 1).unwrap()) == Some(next), "{text}");
        }
    }

    #[test]
    fn a_mistake_says_what_it_is() {
        for (text, expected) in [
            ("every hour", "five fields"),
            ("60 * * * *", "60 isn't a minute from 0 to 59"),
            ("0 0 * * 0", "0 isn't a weekday from 1 to 7"),
            ("0 0 * foo *", "foo isn't a month"),
            ("*/0 * * * *", "has a step"),
            ("0 0 * * sat-sun", "goes backwards"),
            ("*,5 * * * *", "can't be in a list"),
            ("0 0 30 2 *", "no such day"),
            ("0 0 * * 2#6", "after #"),
        ] {
            let e = Cron::parse(text).unwrap_err();
            assert!(e.contains(expected), "{text} gave {e}");
        }
    }
}
