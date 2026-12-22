//! The local clock.
//!
//! A transcript is stamped with the time of day and an exported file is
//! named after the date, so the app has to know what a moment in time is
//! called where the user is. `cloakiq-core` leaves reading the clock to
//! whoever runs it; on Windows that is the C runtime's conversion, which
//! knows the time zone and daylight saving.

use cloakiq_core::export::LocalTime;

/// What the C runtime fills in for a moment in time.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Tm {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    dst: i32,
}

impl From<Tm> for LocalTime {
    /// The C runtime counts the months from January and the years from 1900.
    fn from(tm: Tm) -> LocalTime {
        LocalTime {
            year: tm.year + 1900,
            month: (tm.mon + 1) as u32,
            day: tm.mday as u32,
            hour: tm.hour as u32,
            minute: tm.min as u32,
        }
    }
}

/// The local date and time of a moment given in milliseconds since the Unix
/// epoch.
#[cfg(windows)]
pub fn local_time(ms: f64) -> LocalTime {
    extern "C" {
        fn _localtime64_s(result: *mut Tm, time: *const i64) -> i32;
    }

    let seconds = seconds(ms);
    let mut tm = Tm::default();
    // SAFETY: both pointers are to values on this stack frame that outlive
    // the call, and the function only writes through the first of them.
    let code = unsafe { _localtime64_s(&mut tm, &seconds) };
    if code != 0 {
        // A moment the C runtime has no answer for (too far away, or not a
        // number): the same moment in UTC is better than the year 1900.
        return utc(ms);
    }
    tm.into()
}

/// The same, in UTC, for machines that have no time zone to ask.
#[cfg(not(windows))]
pub fn local_time(ms: f64) -> LocalTime {
    utc(ms)
}

/// The whole seconds of a moment, kept inside the years 1 to 9999 so that
/// the arithmetic below cannot overflow on a moment that is not a number.
fn seconds(ms: f64) -> i64 {
    (ms / 1000.0)
        .floor()
        .clamp(-62_135_596_800.0, 253_402_300_799.0) as i64
}

/// A moment in UTC.
fn utc(ms: f64) -> LocalTime {
    let seconds = seconds(ms);
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    LocalTime {
        year,
        month,
        day,
        hour: (rest / 3_600) as u32,
        minute: ((rest % 3_600) / 60) as u32,
    }
}

/// The calendar date of a count of days since 1970-01-01, by Howard
/// Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year } as i32, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> LocalTime {
        LocalTime {
            year,
            month,
            day,
            hour,
            minute,
        }
    }

    #[test]
    fn the_c_runtime_counts_from_1900_and_january() {
        let tm = Tm {
            sec: 30,
            min: 5,
            hour: 14,
            mday: 3,
            mon: 11,
            year: 126,
            wday: 4,
            yday: 336,
            dst: 0,
        };
        assert_eq!(LocalTime::from(tm), at(2026, 12, 3, 14, 5));
    }

    #[test]
    fn utc_reads_the_calendar() {
        assert_eq!(utc(0.0), at(1970, 1, 1, 0, 0));
        // 2024-02-29 12:00:00 UTC, a leap day.
        assert_eq!(utc(1_709_208_000_000.0), at(2024, 2, 29, 12, 0));
        // 2000-03-01 00:00:00 UTC, the day after a century leap day.
        assert_eq!(utc(951_868_800_000.0), at(2000, 3, 1, 0, 0));
        // The clock the parity fixtures are written against.
        assert_eq!(utc(1_796_293_800_000.0), at(2026, 12, 3, 10, 30));
        // A moment before the epoch is still a real date.
        assert_eq!(utc(-1_000.0), at(1969, 12, 31, 23, 59));
    }

    #[test]
    fn a_moment_that_is_not_a_number_does_not_panic() {
        assert_eq!(utc(f64::NAN), at(1970, 1, 1, 0, 0));
    }

    #[test]
    fn a_moment_outside_the_calendar_is_kept_inside_it() {
        assert_eq!(utc(f64::INFINITY), at(9999, 12, 31, 23, 59));
        assert_eq!(utc(f64::NEG_INFINITY), at(1, 1, 1, 0, 0));
    }

    #[cfg(not(windows))]
    #[test]
    fn without_a_time_zone_the_clock_is_utc() {
        assert_eq!(local_time(1_709_208_000_000.0), at(2024, 2, 29, 12, 0));
    }
}
