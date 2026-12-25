//! The payoff table's spot rows and valuation dates.

use chrono::{Datelike, NaiveTime, TimeZone, Weekday};
use chrono_tz::America::New_York;

use crate::market;

/// Instants this close to now or to the front expiry add no column of their own.
const DATE_MARGIN_MS: i64 = 30 * 60 * 1000;

/// Evenly spaced spots either side of the current one, highest first. An odd
/// row count puts the exact spot in the middle.
pub(crate) fn spots(spot: i64, range_percent: f64, rows: u32) -> Vec<i64> {
    let half = i64::from(rows / 2);
    let width = spot as f64 * range_percent / 100.0;
    (-half..=half)
        .rev()
        .map(|step| spot + (width * step as f64 / half as f64).round() as i64)
        .collect()
}

/// Valuation instants from now to the front expiry, at most `columns` of them:
/// both ends and the opens and closes of the ET weekdays between. Too many
/// keeps the closes, then an evenly spaced subset. None once the front expiry
/// has passed.
pub(crate) fn dates(as_of: i64, front: i64, columns: u32) -> Option<Vec<i64>> {
    if front <= as_of {
        return (front == as_of).then(|| vec![front]);
    }
    let room = (columns as usize).checked_sub(2)?;
    let open = NaiveTime::from_hms_opt(9, 30, 0)?;
    let close = NaiveTime::from_hms_opt(16, 0, 0)?;
    let last = market::eastern_date(front)?;
    let mut opens_and_closes = Vec::new();
    let mut closes = Vec::new();
    let mut date = market::eastern_date(as_of)?;
    while date <= last {
        if !matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            for time in [open, close] {
                let at = New_York
                    .from_local_datetime(&date.and_time(time))
                    .single()?
                    .timestamp_millis();
                if at > as_of.saturating_add(DATE_MARGIN_MS)
                    && at < front.saturating_sub(DATE_MARGIN_MS)
                {
                    opens_and_closes.push(at);
                    if time == close {
                        closes.push(at);
                    }
                }
            }
        }
        date = date.succ_opt()?;
    }
    let between = if opens_and_closes.len() <= room {
        opens_and_closes
    } else if closes.len() <= room {
        closes
    } else {
        (1..=room)
            .map(|index| closes[index * (closes.len() + 1) / (room + 1) - 1])
            .collect()
    };
    Some(
        std::iter::once(as_of)
            .chain(between)
            .chain([front])
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(text)
            .unwrap()
            .timestamp_millis()
    }

    fn all(texts: &[&str]) -> Vec<i64> {
        texts.iter().map(|text| at(text)).collect()
    }

    #[test]
    fn rows_are_centered_on_spot_from_high_to_low() {
        assert_eq!(
            spots(1_000_001, 10.0, 5),
            [1_100_001, 1_050_001, 1_000_001, 950_001, 900_001]
        );
    }

    #[test]
    fn a_weekend_adds_no_columns() {
        let (now, front) = ("2026-12-25T12:00:00-05:00", "2026-12-28T16:00:00-05:00");
        assert_eq!(
            dates(at(now), at(front), 16),
            Some(all(&[
                now,
                "2026-12-25T16:00:00-05:00",
                "2026-12-28T09:30:00-05:00",
                front
            ]))
        );
    }

    #[test]
    fn instants_follow_daylight_time() {
        // Daylight time begins on Sunday 2027-03-14.
        let (now, front) = ("2027-03-12T12:00:00-05:00", "2027-03-15T16:00:00-04:00");
        assert_eq!(
            dates(at(now), at(front), 16),
            Some(all(&[
                now,
                "2027-03-12T16:00:00-05:00",
                "2027-03-15T09:30:00-04:00",
                front
            ]))
        );
    }

    #[test]
    fn expiry_day_skips_instants_beside_either_end() {
        let (now, front) = ("2026-12-24T09:10:00-05:00", "2026-12-24T16:00:00-05:00");
        assert_eq!(dates(at(now), at(front), 16), Some(all(&[now, front])));
        let early = "2026-12-24T08:00:00-05:00";
        assert_eq!(
            dates(at(early), at(front), 16),
            Some(all(&[early, "2026-12-24T09:30:00-05:00", front]))
        );
    }

    #[test]
    fn long_horizons_keep_closes_then_an_even_subset() {
        let (now, front) = ("2027-06-07T08:00:00-04:00", "2027-06-11T16:00:00-04:00");
        // Nine opens and closes lie between, four of them closes.
        let closes = dates(at(now), at(front), 8).unwrap();
        assert_eq!(
            closes,
            all(&[
                now,
                "2027-06-07T16:00:00-04:00",
                "2027-06-08T16:00:00-04:00",
                "2027-06-09T16:00:00-04:00",
                "2027-06-10T16:00:00-04:00",
                front
            ])
        );
        assert_eq!(
            dates(at(now), at(front), 4),
            Some(vec![closes[0], closes[1], closes[3], closes[5]])
        );
        assert_eq!(dates(at(now), at(front), 2), Some(all(&[now, front])));
        let far = at("2029-06-15T16:00:00-04:00");
        let thinned = dates(at(now), far, 16).unwrap();
        assert_eq!(thinned.len(), 16);
        assert!(thinned.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn a_passed_front_expiry_has_no_dates() {
        let front = at("2026-12-24T16:00:00-05:00");
        assert_eq!(dates(front + 1, front, 8), None);
        assert_eq!(dates(front, front, 8), Some(vec![front]));
    }
}
