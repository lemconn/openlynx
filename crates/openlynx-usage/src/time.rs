use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DAY_MS: i64 = 86_400_000;
const MIN_OFFSET_MINUTES: i32 = -840;
const MAX_OFFSET_MINUTES: i32 = 840;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UsageWindow {
    #[default]
    #[serde(rename = "7d")]
    SevenDays,
    #[serde(rename = "30d")]
    ThirtyDays,
    #[serde(rename = "month")]
    ThisMonth,
    #[serde(rename = "all")]
    All,
}

impl UsageWindow {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "7d" => Some(Self::SevenDays),
            "30d" => Some(Self::ThirtyDays),
            "month" => Some(Self::ThisMonth),
            "all" => Some(Self::All),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SevenDays => "7d",
            Self::ThirtyDays => "30d",
            Self::ThisMonth => "month",
            Self::All => "all",
        }
    }

    /// Inclusive `(start_day, end_day)` in local days since Unix epoch.
    pub fn day_bounds(self, now_ms: i64, utc_offset_minutes: i32) -> (Option<i64>, i64) {
        let today = local_day_index(now_ms, utc_offset_minutes);
        let start = match self {
            Self::SevenDays => Some(today - 6),
            Self::ThirtyDays => Some(today - 29),
            Self::ThisMonth => {
                let (year, month, _) = civil_from_days(today);
                Some(days_from_civil(year, month, 1))
            }
            Self::All => None,
        };
        (start, today)
    }

    /// Lower-bound UTC timestamp in ms (with 1-day margin) for SQL prefiltering.
    pub fn since_ms_with_margin(self, now_ms: i64, utc_offset_minutes: i32) -> Option<i64> {
        let (start_day, _) = self.day_bounds(now_ms, utc_offset_minutes);
        start_day.map(|day| {
            let offset_ms = i64::from(clamp_offset(utc_offset_minutes)) * 60_000;
            day * DAY_MS - offset_ms - DAY_MS
        })
    }
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(i64::MAX)
}

pub fn clamp_offset(minutes: i32) -> i32 {
    minutes.clamp(MIN_OFFSET_MINUTES, MAX_OFFSET_MINUTES)
}

pub fn local_day_index(ts_ms: i64, utc_offset_minutes: i32) -> i64 {
    let offset_ms = i64::from(clamp_offset(utc_offset_minutes)) * 60_000;
    ts_ms.saturating_add(offset_ms).div_euclid(DAY_MS)
}

pub fn format_day(day_index: i64) -> String {
    let (y, m, d) = civil_from_days(day_index);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Howard Hinnant civil-from-days algorithm (Gregorian calendar).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

/// Howard Hinnant days-from-civil algorithm (days since 1970-01-01).
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(m);
    let d = u64::from(d);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Parse RFC3339 timestamp string (e.g. `2026-12-21T04:40:44.123Z` or `+08:00`) into Unix ms.
pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 20 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !matches!(bytes.get(10), Some(b'T' | b't' | b' '))
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    let hour: i64 = s[11..13].parse().ok()?;
    let min: i64 = s[14..16].parse().ok()?;
    let sec: i64 = s[17..19].parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&min)
        || !(0..=60).contains(&sec)
    {
        return None;
    }

    let mut rest = &s[19..];
    let mut millis: i64 = 0;
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digits_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if digits_len == 0 {
            return None;
        }
        let frac = &after_dot[..digits_len];
        let padded = match frac.len() {
            1 => frac.parse::<i64>().ok()? * 100,
            2 => frac.parse::<i64>().ok()? * 10,
            _ => frac[..3].parse::<i64>().ok()?,
        };
        millis = padded;
        rest = &after_dot[digits_len..];
    }

    let offset_sec: i64 = if rest.eq_ignore_ascii_case("z") {
        0
    } else if let Some(tz) = rest.strip_prefix('+').or_else(|| rest.strip_prefix('-')) {
        let sign = if rest.starts_with('-') { -1 } else { 1 };
        let (tz_h, tz_m) = if tz.len() == 5 && tz.as_bytes()[2] == b':' {
            (tz[0..2].parse::<i64>().ok()?, tz[3..5].parse::<i64>().ok()?)
        } else if tz.len() == 4 {
            (tz[0..2].parse::<i64>().ok()?, tz[2..4].parse::<i64>().ok()?)
        } else {
            return None;
        };
        if tz_h > 23 || tz_m > 59 {
            return None;
        }
        sign * (tz_h * 3600 + tz_m * 60)
    } else {
        return None;
    };

    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3600 + min * 60 + sec - offset_sec;
    Some(secs * 1000 + millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc3339_variants_and_formats_local_days() {
        let utc_ms = parse_rfc3339_ms("2026-12-21T00:30:00.250Z").unwrap();
        let offset_ms = parse_rfc3339_ms("2026-12-21T08:30:00.250+08:00").unwrap();
        assert_eq!(utc_ms, offset_ms);
        assert_eq!(format_day(local_day_index(utc_ms, 0)), "2026-12-21");
        // 2026-12-20T22:00:00Z is Dec 20 in UTC, Dec 21 in UTC+8.
        let late_utc = parse_rfc3339_ms("2026-12-20T22:00:00Z").unwrap();
        assert_eq!(format_day(local_day_index(late_utc, 0)), "2026-12-20");
        assert_eq!(format_day(local_day_index(late_utc, 480)), "2026-12-21");
    }
}
