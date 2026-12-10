//! RFC3339 UTC timestamp parsing for message grouping. Fail-open: anything
//! that is not exactly `YYYY-MM-DDThh:mm:ssZ` yields None and simply does
//! not group — never panics, never guesses.

/// Parses an ISO8601 UTC string (`...Z` only) into unix seconds.
pub fn parse_created_at(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    // Exact shape: YYYY-MM-DDThh:mm:ssZ
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
    {
        return None;
    }
    let num = |range: std::ops::Range<usize>| -> Option<i64> {
        std::str::from_utf8(&b[range.clone()]).ok()?.parse().ok()
    };
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(|c| c.is_ascii_digit());
    if !(digits(0..4)
        && digits(5..7)
        && digits(8..10)
        && digits(11..13)
        && digits(14..16)
        && digits(17..19))
    {
        return None;
    }
    let year = num(0..4)?;
    let month = num(5..7)?;
    let day = num(8..10)?;
    let hour = num(11..13)?;
    let minute = num(14..16)?;
    let second = num(17..19)?;
    if !(1..=12).contains(&month)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=59).contains(&second)
    {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days_in_month = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day < 1 || day > days_in_month[(month - 1) as usize] {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second)
}

/// Formats unix seconds as a zero-padded 24-hour `HH:MM` UTC clock string —
/// what hover timestamps show next to a message group.
pub fn format_clock(ts: i64) -> String {
    let t = ts.rem_euclid(86_400);
    format!("{:02}:{:02}", t / 3600, (t % 3600) / 60)
}

/// Days since the unix epoch for a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

#[cfg(test)]
mod tests {
    use super::parse_created_at;

    #[test]
    fn parses_utc_timestamp_to_exact_epoch_seconds() {
        assert_eq!(
            parse_created_at("2026-12-10T03:04:05Z"),
            Some(1_796_871_845)
        );
    }

    #[test]
    fn empty_string_is_none() {
        assert_eq!(parse_created_at(""), None);
    }

    #[test]
    fn garbage_is_none() {
        assert_eq!(parse_created_at("not-a-date"), None);
    }

    #[test]
    fn non_utc_offset_is_none() {
        // UTC-only contract: a +02:00 timestamp is ambiguous enough to skip.
        assert_eq!(parse_created_at("2026-12-10T03:04:05+02:00"), None);
    }

    #[test]
    fn clock_format_is_zero_padded_24h_utc() {
        assert_eq!(super::format_clock(1_796_871_845), "03:04");
        // Negative epochs wrap via euclidean modulo rather than panicking.
        assert_eq!(super::format_clock(-1), "23:59");
        assert_eq!(super::format_clock(0), "00:00");
    }
}
