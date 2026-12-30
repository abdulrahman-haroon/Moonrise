use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use moonrise_domain::action::Action;
use moonrise_domain::wire::Response;

const MAX_LENGTH: usize = 200;
const MAX_LEAP_GAP: i16 = 8;
const DECIMALS: u32 = 10;
const FULL_DATE: &str = "%A, %-d %B %Y (%F)";
const CLOCK: &str = "%H:%M (%-I:%M %p)";
const UNREADABLE: &str = "That sum could not be read. Use digits with + - * / ^ % and brackets";
const TOO_BIG: &str = "The numbers in that sum are too large or too small to work out";
const BAD_DATE: &str = "That is not a real date. Use YYYY-MM-DD or MM-DD";

pub fn calculate(action: &Action) -> Result<Response, String> {
    let text = match action {
        Action::Calculate { expression } => sum(expression)?,
        Action::Countdown { date } => countdown(date, now()?.date())?,
        Action::WorldClock { zone, time, .. } if time.is_empty() => world_clock(zone, &now()?)?,
        Action::WorldClock { zone, time, from } => convert(time, from, zone, &now()?)?,
        _ => return Err("That cannot be worked out on this PC".to_owned()),
    };
    Ok(Response::Found {
        text,
        source: "worked out on this PC".to_owned(),
        links: vec![],
    })
}

fn now() -> Result<ZonedDateTime, String> {
    let zone = TimeZone::try_system().map_err(|_| "This PC's time zone could not be read")?;
    Ok(Timestamp::now().to_zoned_datetime(zone))
}

fn count(number: i32, unit: &str) -> String {
    let plural = if number == 1 { "" } else { "s" };
    format!("{number} {unit}{plural}")
}

fn target(text: &str, today: Date) -> Option<Date> {
    let parts: Vec<&str> = text.trim().split('-').collect();
    match parts[..] {
        [year, month, day] if year.len() == 4 => {
            Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).ok()
        }
        [month, day] => {
            let (month, day) = (month.parse().ok()?, day.parse().ok()?);
            (0..=MAX_LEAP_GAP)
                .filter_map(|years| Date::new(today.year() + years, month, day).ok())
                .find(|date| *date >= today)
        }
        _ => None,
    }
}

fn countdown(text: &str, today: Date) -> Result<String, String> {
    let date = target(text, today).ok_or(BAD_DATE)?;
    let days = today.until(date).map_err(|_| BAD_DATE)?.get_days();
    let size = days.abs();
    let gap = match days {
        0 => "today".to_owned(),
        1.. => format!("{} from today", count(size, "day")),
        _ => format!("{} ago", count(size, "day")),
    };
    let weeks = match (size / 7, size % 7) {
        _ if size <= 13 => String::new(),
        (weeks, 0) => format!(", which is exactly {}", count(weeks, "week")),
        (weeks, rest) => format!(
            ", which is {} and {}",
            count(weeks, "week"),
            count(rest, "day")
        ),
    };
    Ok(format!(
        "{} is {gap}{weeks}. Today is {}.",
        date.strftime(FULL_DATE),
        today.strftime(FULL_DATE)
    ))
}

fn named(zone: &str) -> Result<TimeZone, String> {
    TimeZone::get(&zone.trim().replace(' ', "_"))
        .ok()
        .filter(|zone| !zone.is_unknown())
        .ok_or_else(|| {
            "That time zone is not known. Use an IANA name such as Asia/Tokyo".to_owned()
        })
}

fn convert(time: &str, from: &str, to: &str, here: &ZonedDateTime) -> Result<String, String> {
    const UNCLEAR: &str = "That is not a time. Use HH:MM on the 24 hour clock";
    let time: Time = time.trim().parse().map_err(|_| UNCLEAR)?;
    let from = if from.is_empty() {
        here.time_zone().clone()
    } else {
        named(from)?
    };
    let start = here
        .with_time_zone(from)
        .with()
        .time(time)
        .build()
        .map_err(|_| UNCLEAR)?;
    let end = start.with_time_zone(named(to)?);
    let said = |moment: &ZonedDateTime| {
        format!(
            "{} on {} in {}",
            moment.strftime(CLOCK),
            moment.strftime(FULL_DATE),
            moment.time_zone().iana_name().unwrap_or("this PC's zone")
        )
    };
    Ok(format!("{} is {}.", said(&start), said(&end)))
}

fn world_clock(zone: &str, here: &ZonedDateTime) -> Result<String, String> {
    let zone = named(zone)?;
    let there = here.with_time_zone(zone);
    let minutes = (there.offset().seconds() - here.offset().seconds()) / 60;
    let size = minutes.abs();
    let gap = match (size / 60, size % 60) {
        (0, rest) => count(rest, "minute"),
        (hours, 0) => count(hours, "hour"),
        (hours, rest) => format!(
            "{} and {} ({} hours)",
            count(hours, "hour"),
            count(rest, "minute"),
            f64::from(size) / 60.0
        ),
    };
    let difference = match minutes {
        0 => "the same time as".to_owned(),
        1.. => format!("{gap} ahead of"),
        _ => format!("{gap} behind"),
    };
    Ok(format!(
        "In {} it is {} on {}, UTC{}. That is {difference} this PC, where it is {} on {}.",
        there.time_zone().iana_name().unwrap_or("that zone"),
        there.strftime(CLOCK),
        there.strftime(FULL_DATE),
        there.strftime("%:z"),
        here.strftime(CLOCK),
        here.strftime(FULL_DATE)
    ))
}

fn sum(expression: &str) -> Result<String, String> {
    let expression = expression.trim();
    if expression.len() > MAX_LENGTH {
        return Err("That sum is too long".to_owned());
    }
    let plain = expression
        .replace("**", "^")
        .replace("of", "*")
        .replace(['x', 'X', '×'], "*")
        .replace('÷', "/")
        .replace('−', "-");
    let mut parser = Parser { rest: &plain };
    let value = parser.sum()?;
    if !parser.rest.trim().is_empty() {
        return Err(UNREADABLE.to_owned());
    }
    let (result, exact) = value.show().ok_or(TOO_BIG)?;
    let equals = if exact { "=" } else { "is about" };
    let near = value.near().abs();
    let percent = if near > 0.0 && near < 1.0 {
        let (percent, _) = value
            .apply('*', Number::Exact(100, 1))?
            .show()
            .ok_or(TOO_BIG)?;
        format!(", or {percent}%")
    } else {
        String::new()
    };
    Ok(format!("{expression} {equals} {result}{percent}"))
}

#[derive(Clone, Copy)]
enum Number {
    Exact(i128, i128),
    Near(f64),
}

impl Number {
    fn near(self) -> f64 {
        match self {
            Self::Exact(top, bottom) => top as f64 / bottom as f64,
            Self::Near(value) => value,
        }
    }

    fn apply(self, operator: char, other: Self) -> Result<Self, String> {
        let (a, b) = (self.near(), other.near());
        if b == 0.0 && operator == '/' || a == 0.0 && b < 0.0 && operator == '^' {
            return Err("A number cannot be divided by zero".to_owned());
        }
        if let (Self::Exact(a, b), Self::Exact(c, d)) = (self, other)
            && let Some((top, bottom)) = exact(operator, (a, b), (c, d))
        {
            return Ok(Self::Exact(top, bottom));
        }
        let value = match operator {
            '+' => a + b,
            '-' => a - b,
            '*' => a * b,
            '/' => a / b,
            _ => a.powf(b),
        };
        if value.is_nan() {
            Err("That sum has no real answer".to_owned())
        } else if value.is_infinite()
            || value == 0.0 && a != 0.0 && b != 0.0 && !matches!(operator, '+' | '-')
        {
            Err(TOO_BIG.to_owned())
        } else if matches!(operator, '+' | '-') && value.abs() < a.abs() * 1e-13 {
            Ok(Self::Near(0.0))
        } else {
            Ok(Self::Near(value))
        }
    }

    fn show(self) -> Option<(String, bool)> {
        if let Self::Exact(top, bottom) = self
            && let Some(shown) = decimal(top, bottom)
        {
            return Some(shown);
        }
        let rounded: f64 = format!("{:.11e}", self.near()).parse().ok()?;
        (rounded == 0.0 || (1e-27..1e38).contains(&rounded.abs()))
            .then(|| ((rounded + 0.0).to_string(), false))
    }
}

fn exact(operator: char, (a, b): (i128, i128), (c, d): (i128, i128)) -> Option<(i128, i128)> {
    let (left, right) = (a.checked_mul(d), c.checked_mul(b));
    match operator {
        '+' => reduce(left?.checked_add(right?)?, b.checked_mul(d)?),
        '-' => reduce(left?.checked_sub(right?)?, b.checked_mul(d)?),
        '*' => reduce(a.checked_mul(c)?, b.checked_mul(d)?),
        '/' => reduce(left?, right?),
        _ if d == 1 => {
            let power = u32::try_from(c.unsigned_abs()).ok()?;
            let (top, bottom) = if c < 0 { (b, a) } else { (a, b) };
            reduce(top.checked_pow(power)?, bottom.checked_pow(power)?)
        }
        _ => None,
    }
}

fn reduce(top: i128, bottom: i128) -> Option<(i128, i128)> {
    let (mut divisor, mut rest) = (top.checked_abs()?, bottom.checked_abs()?);
    while rest != 0 {
        (divisor, rest) = (rest, divisor % rest);
    }
    let divisor = divisor * bottom.signum();
    Some((top.checked_div(divisor)?, bottom.checked_div(divisor)?))
}

fn decimal(top: i128, bottom: i128) -> Option<(String, bool)> {
    let size = top.checked_abs()?;
    let places = if bottom == 1 {
        0
    } else {
        DECIMALS + (bottom as f64 / size as f64).log10().max(0.0) as u32
    };
    let scaled = size.checked_mul(10_i128.checked_pow(places)?)?;
    let exact = scaled % bottom == 0;
    let rounded = scaled.checked_add(bottom / 2)? / bottom;
    let places = places as usize;
    let digits = format!("{rounded:0>width$}", width = places + 1);
    let (whole, fraction) = digits.split_at(digits.len() - places);
    let sign = if top < 0 { "-" } else { "" };
    let text = format!("{sign}{whole}.{fraction}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    Some((text.to_owned(), exact))
}

struct Parser<'a> {
    rest: &'a str,
}

impl Parser<'_> {
    fn take(&mut self, wanted: &[char]) -> Option<char> {
        self.rest = self.rest.trim_start();
        let next = self.rest.chars().next().filter(|c| wanted.contains(c))?;
        self.rest = &self.rest[next.len_utf8()..];
        Some(next)
    }

    fn sum(&mut self) -> Result<Number, String> {
        let (mut total, mut share) = self.product()?;
        while let Some(operator) = self.take(&['+', '-']) {
            let (mut value, percent) = self.product()?;
            if percent && !share {
                value = total.apply('*', value)?;
            }
            share &= percent;
            total = total.apply(operator, value)?;
        }
        Ok(total)
    }

    fn product(&mut self) -> Result<(Number, bool), String> {
        let (mut total, mut percent) = self.signed()?;
        while let Some(operator) = self.take(&['*', '/']) {
            total = total.apply(operator, self.signed()?.0)?;
            percent = false;
        }
        Ok((total, percent))
    }

    fn signed(&mut self) -> Result<(Number, bool), String> {
        if self.take(&['-']).is_some() {
            let (value, percent) = self.signed()?;
            return Ok((Number::Exact(-1, 1).apply('*', value)?, percent));
        }
        let mut value = self.atom()?;
        if self.take(&['^']).is_some() {
            value = value.apply('^', self.signed()?.0)?;
        }
        let percent = self.take(&['%']).is_some();
        if percent {
            value = value.apply('/', Number::Exact(100, 1))?;
        }
        Ok((value, percent))
    }

    fn atom(&mut self) -> Result<Number, String> {
        if self.take(&['(']).is_some() {
            let value = self.sum()?;
            return self
                .take(&[')'])
                .map(|_| value)
                .ok_or(UNREADABLE.to_owned());
        }
        self.rest = self.rest.trim_start();
        let end = self
            .rest
            .find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
            .unwrap_or(self.rest.len());
        let (number, rest) = self.rest.split_at(end);
        self.rest = rest;
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
        let mut groups = whole.split(',');
        let grouped = !whole.contains(',')
            || groups.next().is_some_and(|g| (1..=3).contains(&g.len()))
                && groups.all(|g| g.len() == 3);
        if !grouped || fraction.contains(['.', ',']) || whole.len() + fraction.len() == 0 {
            return Err(UNREADABLE.to_owned());
        }
        let digits = format!("{}{fraction}", whole.replace(',', ""));
        let top = digits.parse().map_err(|_| TOO_BIG)?;
        let bottom = 10_i128.checked_pow(fraction.len() as u32).ok_or(TOO_BIG)?;
        let (top, bottom) = reduce(top, bottom).ok_or(TOO_BIG)?;
        Ok(Number::Exact(top, bottom))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn sums_are_exact() {
        for (expression, shown) in [
            ("18*24", "18*24 = 432"),
            ("(18*24)/3", "(18*24)/3 = 144"),
            ("0.1+0.2", "0.1+0.2 = 0.3, or 30%"),
            ("1/3*3", "1/3*3 = 1"),
            ("10/3", "10/3 is about 3.3333333333"),
            ("2/3", "2/3 is about 0.6666666667, or 66.6666666667%"),
            (
                "1/3000000000000",
                "1/3000000000000 is about 0.0000000000003333333333, or 0.00000000003333333333%",
            ),
            ("1,234,567.50 + 1", "1,234,567.50 + 1 = 1234568.5"),
            ("18 x 24", "18 x 24 = 432"),
            ("18×24÷2", "18×24÷2 = 216"),
            ("-2^2", "-2^2 = -4"),
            ("2^3^2", "2^3^2 = 512"),
            ("2^-2", "2^-2 = 0.25, or 25%"),
            ("2**10", "2**10 = 1024"),
            ("5--3", "5--3 = 8"),
            ("10-4-3", "10-4-3 = 3"),
            ("0*-5", "0*-5 = 0"),
            ("2^100", "2^100 = 1267650600228229401496703205376"),
            ("2^0.5", "2^0.5 is about 1.41421356237"),
            ("1000*1.05^30", "1000*1.05^30 is about 4321.94237515"),
            ("1.1^400", "1.1^400 is about 36064014027500000"),
        ] {
            assert_eq!(sum(expression).as_deref(), Ok(shown));
        }
    }

    #[test]
    fn tiny_leftovers_and_lost_values_are_not_answers() {
        assert_eq!(sum("(2^0.5)^2-2").as_deref(), Ok("(2^0.5)^2-2 is about 0"));
        for lost in ["0.1^400", "5/(2^-2000)"] {
            assert_eq!(sum(lost).unwrap_err(), TOO_BIG, "{lost}");
        }
        let here = "2026-12-30T12:00[UTC]".parse().unwrap();
        assert!(world_clock("Etc/Unknown", &here).is_err());
    }

    #[test]
    fn percent_is_a_share_of_what_it_is_added_to() {
        for (expression, shown) in [
            ("15/100*80", "15/100*80 = 12"),
            ("80*15%", "80*15% = 12"),
            ("15% of 80", "15% of 80 = 12"),
            ("80+15%", "80+15% = 92"),
            ("200 - 15%", "200 - 15% = 170"),
            ("100+50*10%", "100+50*10% = 105"),
            ("50%+10%", "50%+10% = 0.6, or 60%"),
        ] {
            assert_eq!(sum(expression).as_deref(), Ok(shown));
        }
    }

    #[test]
    fn bad_sums_fail_without_repeating_them() {
        for expression in [
            "",
            "777 people",
            "777 777",
            "777+",
            "(777",
            "777)",
            "7,77",
            "7.7.7",
            ".",
            "777%5",
            "2(777)",
            "777/0",
            "777%(1-1)",
            "777/(1-1)",
            "0^-777",
            "777^777",
            "777^777777777777",
            "(0-777)^0.5",
            "99999999999999999999999999999999999999999",
            "٧٧٧",
            "777 €",
        ] {
            let error = sum(expression).unwrap_err();
            assert!(!error.contains("777"), "{expression}: {error}");
        }
        assert_eq!(
            sum("5/0").unwrap_err(),
            "A number cannot be divided by zero"
        );
        assert!(sum(&"(".repeat(MAX_LENGTH)).is_err());
        assert!(sum(&"-".repeat(MAX_LENGTH)).is_err());
        assert!(sum(&"(".repeat(1_000_000)).is_err());
    }

    #[test]
    fn valentines_day_is_counted_from_today() {
        assert_eq!(
            countdown("02-14", date(2026, 12, 30)).as_deref(),
            Ok(
                "Sunday, 14 February 2027 (2027-02-14) is 46 days from today, which is 6 weeks and 4 days. Today is Wednesday, 30 December 2026 (2026-12-30)."
            )
        );
    }

    #[test]
    fn countdowns_handle_past_near_and_leap_days() {
        let today = date(2026, 12, 30);
        for (text, start) in [
            (
                "12-30",
                "Wednesday, 30 December 2026 (2026-12-30) is today. ",
            ),
            (
                "12-31",
                "Thursday, 31 December 2026 (2026-12-31) is 1 day from today. ",
            ),
            (
                "12-29",
                "Wednesday, 29 December 2027 (2027-12-29) is 364 days from today, which is exactly 52 weeks. ",
            ),
            (
                "2026-12-25",
                "Friday, 25 December 2026 (2026-12-25) is 5 days ago. ",
            ),
            (
                "2026-12-15",
                "Tuesday, 15 December 2026 (2026-12-15) is 15 days ago, which is 2 weeks and 1 day. ",
            ),
            (
                "02-29",
                "Tuesday, 29 February 2028 (2028-02-29) is 426 days from today, ",
            ),
        ] {
            let shown = countdown(text, today).unwrap();
            assert!(shown.starts_with(start), "{shown}");
        }
        assert!(
            countdown("02-29", date(2096, 3, 1))
                .unwrap()
                .contains("2104")
        );
        for text in [
            "2027-02-29",
            "02-30",
            "13-01",
            "27-02-14",
            "soon",
            "",
            "2027-02-14-1",
        ] {
            assert_eq!(countdown(text, today).unwrap_err(), BAD_DATE);
        }
    }

    fn riyadh(moment: &str) -> ZonedDateTime {
        let zone = TimeZone::get("Asia/Riyadh").unwrap();
        moment.parse::<Timestamp>().unwrap().to_zoned_datetime(zone)
    }

    #[test]
    fn a_time_is_converted_between_two_places() {
        let here = riyadh("2026-12-30T12:00:00Z");
        let text = convert("22:00", "America/New_York", "Europe/Dublin", &here).unwrap_or_default();
        assert!(text.starts_with("22:00 (10:00 PM) on Wednesday"), "{text}");
        assert!(text.contains("is 03:00 (3:00 AM) on Thursday"), "{text}");
        assert!(convert("late", "", "Europe/Dublin", &here).is_err());
    }

    #[test]
    fn tokyo_time_is_compared_with_this_pc() {
        assert_eq!(
            world_clock("Asia/Tokyo", &riyadh("2026-12-30T15:30:00Z")).as_deref(),
            Ok(
                "In Asia/Tokyo it is 00:30 (12:30 AM) on Thursday, 31 December 2026 (2026-12-31), UTC+09:00. That is 6 hours ahead of this PC, where it is 18:30 (6:30 PM) on Wednesday, 30 December 2026 (2026-12-30)."
            )
        );
    }

    #[test]
    fn clocks_follow_daylight_saving_and_part_hours() {
        let (winter, summer) = (
            riyadh("2026-12-30T12:00:00Z"),
            riyadh("2026-07-01T12:00:00Z"),
        );
        for (zone, here, part) in [
            ("America/New York", &winter, "07:00 (7:00 AM)"),
            ("America/New_York", &winter, "8 hours behind this PC"),
            ("America/New_York", &summer, "7 hours behind this PC"),
            (
                "Asia/Kolkata",
                &winter,
                "2 hours and 30 minutes (2.5 hours) ahead of",
            ),
            ("Asia/Riyadh", &winter, "the same time as this PC"),
        ] {
            let shown = world_clock(zone, here).unwrap();
            assert!(shown.contains(part), "{shown}");
        }
        let error = world_clock("Mars/Base 777", &winter).unwrap_err();
        assert!(!error.contains("Mars") && !error.contains("777"));
    }

    #[test]
    fn answers_name_this_pc_as_the_source() {
        for action in [
            Action::Calculate {
                expression: "18*24".to_owned(),
            },
            Action::Countdown {
                date: "02-14".to_owned(),
            },
            Action::WorldClock {
                zone: "Asia/Tokyo".to_owned(),
                time: String::new(),
                from: String::new(),
            },
        ] {
            let Ok(Response::Found { source, links, .. }) = calculate(&action) else {
                panic!("no answer");
            };
            assert_eq!(source, "worked out on this PC");
            assert!(links.is_empty());
        }
    }
}
