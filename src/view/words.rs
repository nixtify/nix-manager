//! Numbers and times as people say them.

use std::time::Duration;

use crate::engine::{check::now, nixlog::duration};

/// So many letters and digits in a row are a revision. A date or a number of a build is shorter.
const REVISION: usize = 20;

const MEBIBYTE: u64 = 1 << 20;
const GIBIBYTE: u64 = 1 << 30;

const MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "3.3 GB", "410.0 MB". Disks and downloads are measured in powers of ten.
pub fn size(bytes: u64) -> String {
    const UNITS: [(u64, &str); 5] = [
        (1_000_000_000_000_000, "PB"),
        (1_000_000_000_000, "TB"),
        (1_000_000_000, "GB"),
        (1_000_000, "MB"),
        (1_000, "kB"),
    ];
    match UNITS.iter().find(|(unit, _)| bytes >= *unit) {
        Some((unit, name)) => format!("{:.1} {name}", bytes as f64 / *unit as f64),
        None if bytes == 1 => "1 byte".into(),
        None => format!("{bytes} bytes"),
    }
}

/// "3.3 GiB", "410 MiB". Memory is sold in powers of two: with the other units, 32 GB would read as 34.4 GB.
pub fn memory(bytes: u64) -> String {
    match bytes {
        ..MEBIBYTE => format!("{} KiB", bytes >> 10),
        MEBIBYTE..GIBIBYTE => format!("{:.0} MiB", bytes as f64 / MEBIBYTE as f64),
        _ => format!("{:.1} GiB", bytes as f64 / GIBIBYTE as f64),
    }
}

/// "+12 MB" or "−3 MB". Changes that nobody would notice are left out.
pub fn growth(bytes: i64) -> String {
    if bytes.unsigned_abs() < 100_000 {
        return String::new();
    }
    format!("{}{}", if bytes < 0 { "−" } else { "+" }, size(bytes.unsigned_abs()))
}

/// "1 package", "2 packages"
pub fn count(number: usize, one: &str) -> String {
    // "entry" becomes "entries", but "day" becomes "days".
    let is_short = |start: &&str| !start.ends_with(['a', 'e', 'o', 'u']);
    let end = if one.ends_with('s') { "es" } else { "s" };
    let (start, end) = one.strip_suffix('y').filter(is_short).map_or((one, end), |start| (start, "ies"));
    match number {
        1 => format!("1 {one}"),
        _ => format!("{} {start}{end}", thousands(number)),
    }
}

fn length(seconds: i64) -> String {
    let (number, unit) = match seconds {
        ..60 => return "a moment".into(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        86_400..1_209_600 => (seconds / 86_400, "day"),
        1_209_600..5_184_000 => (seconds / 604_800, "week"),
        5_184_000..63_072_000 => (seconds / 2_592_000, "month"),
        _ => (seconds / 31_536_000, "year"),
    };
    count(number as usize, unit)
}

/// "9.4 / 32 GB", with the unit only once where both have the same.
pub fn part_of(part: u64, whole: u64, size: fn(u64) -> String) -> String {
    let (part, whole) = (size(part), size(whole));
    match (part.rsplit_once(' '), whole.rsplit_once(' ')) {
        (Some((number, unit)), Some((_, other))) if unit == other => format!("{number} / {whole}"),
        _ => format!("{part} / {whole}"),
    }
}

/// "0.6 of 20.1 GB". Both have the unit of the larger one, so that the text keeps its width while the number moves.
pub fn share(part: u64, whole: u64) -> String {
    let all = size(whole);
    let unit = all.rsplit_once(' ').map_or("", |(_, unit)| unit);
    let one = match unit {
        "kB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return format!("{part} of {all}"),
    };
    format!("{:.1} of {all}", part.min(whole) as f64 / one)
}

/// "0.7 / 15.7 GiB". Both have the unit of the larger one, so that the text keeps its width while the number moves.
pub fn memory_of(part: u64, whole: u64) -> String {
    let whole_words = memory(whole).replace(".0 ", " ");
    if whole < GIBIBYTE {
        return format!("{:.0} / {whole_words}", part as f64 / MEBIBYTE as f64);
    }
    format!("{:.1} / {whole_words}", part as f64 / GIBIBYTE as f64)
}

/// "1,204"
pub fn thousands(number: usize) -> String {
    let digits = number.to_string();
    let groups: Vec<&str> = digits
        .as_bytes()
        .rchunks(3)
        .rev()
        .map(|group| std::str::from_utf8(group).unwrap_or_default())
        .collect();
    groups.join(",")
}

/// "1.2 MB/s", "161 MB/s". Single bytes are nothing that anybody wants to read about.
pub fn rate(bytes: f64) -> String {
    let (number, unit) = match bytes {
        ..1e3 => return "0 kB/s".into(),
        ..1e6 => return format!("{:.0} kB/s", bytes / 1e3),
        ..1e9 => (bytes / 1e6, "MB/s"),
        _ => (bytes / 1e9, "GB/s"),
    };
    if number < 9.95 { format!("{number:.1} {unit}") } else { format!("{number:.0} {unit}") }
}

/// How long something took, also if that was hardly anything.
pub fn took(time: Duration) -> String {
    if time.as_secs() > 0 { duration(time) } else { "under 1 s".into() }
}

/// "3 hours, 12 min", for something that goes on.
pub fn span(seconds: i64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60);
    let of = |number: i64, one: &str| count(number as usize, one);
    match (days, hours, minutes) {
        (0, 0, minutes) => format!("{minutes} min"),
        (0, hours, 0) => of(hours, "hour"),
        (0, hours, minutes) => format!("{}, {minutes} min", of(hours, "hour")),
        (days, 0, _) => of(days, "day"),
        (days, hours, _) => format!("{}, {}", of(days, "day"), of(hours, "hour")),
    }
}

/// "24 s", "2 min 30 s", "3 h 21 min", for places with little room.
pub fn short_span(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60);
    let (large, small) = match (days, hours, minutes) {
        (0, 0, 0) => return format!("{seconds} s"),
        (0, 0, minutes) => ((minutes, "min"), (seconds % 60, "s")),
        (0, hours, minutes) => ((hours, "h"), (minutes, "min")),
        (1, hours, _) => ((1, "day"), (hours, "h")),
        (days, hours, _) => ((days, "days"), (hours, "h")),
    };
    let rest = if small.0 == 0 { String::new() } else { format!(" {} {}", small.0, small.1) };
    format!("{} {}{rest}", large.0, large.1)
}

/// "5 minutes ago"
pub fn ago(time: i64) -> String {
    match now() - time {
        ..60 => "just now".into(),
        seconds => format!("{} ago", length(seconds)),
    }
}

/// "5 min", for places with little room.
pub fn since(time: i64) -> String {
    length((now() - time).max(0)).replace("minute", "min").replace("mins", "min")
}

/// "3 weeks old"
pub fn age(time: i64) -> String {
    match now() - time {
        ..86_400 => "from today".into(),
        seconds => format!("{} old", length(seconds)),
    }
}

/// The parts of a time, where this computer is.
fn local(time: i64) -> Option<libc::tm> {
    // SAFETY: Both are only used during the call, and all zeros are a valid `tm`.
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        (!libc::localtime_r(&time, &mut parts).is_null()).then_some(parts)
    }
}

/// "16 Dec"
fn day(parts: &libc::tm) -> String {
    let month = usize::try_from(parts.tm_mon).ok().and_then(|month| MONTHS.get(month));
    format!("{} {}", parts.tm_mday, month.unwrap_or(&""))
}

/// "14:05"
fn clock(parts: &libc::tm) -> String {
    format!("{:02}:{:02}", parts.tm_hour, parts.tm_min)
}

/// "16 Dec 2026, 14:05"
pub fn date(time: i64) -> String {
    let words = |parts| format!("{} {}, {}", day(&parts), parts.tm_year + 1900, clock(&parts));
    local(time).map(words).unwrap_or_default()
}

/// "Today, 14:05", for something that happened a short while ago.
pub fn moment(time: i64) -> String {
    let Some(then) = local(time) else { return String::new() };
    let is_on = |day: Option<libc::tm>| {
        day.is_some_and(|day| (day.tm_year, day.tm_yday) == (then.tm_year, then.tm_yday))
    };
    let today = local(now());
    // Noon is always a day apart, also when the clocks change.
    let yesterday = today.and_then(|today| local(now() - 86_400 + i64::from(12 - today.tm_hour) * 3600));
    let day = match () {
        () if is_on(today) => "Today".into(),
        () if is_on(yesterday) => "Yesterday".into(),
        () => day(&then),
    };
    format!("{day}, {}", clock(&then))
}

/// "16 Dec, 14:05", or only "16 Dec", for places with little room.
pub fn short_date(time: i64, has_time: bool) -> String {
    let words = |parts| if has_time { format!("{}, {}", day(&parts), clock(&parts)) } else { day(&parts) };
    local(time).map(words).unwrap_or_default()
}

/// The first letters of a revision, which are enough to tell it apart.
pub fn short(revision: &str) -> &str {
    revision.get(..7).unwrap_or(revision)
}

/// A version as somebody reads it. Of a whole revision in it, the first letters are enough.
pub fn version(text: &str) -> String {
    let mut short = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        let is_hex = |letter: char| matches!(letter, '0'..='9' | 'a'..='f');
        let end = rest.find(|letter| !is_hex(letter)).unwrap_or(rest.len());
        let (run, other) = rest.split_at(end);
        short.push_str(if run.len() >= REVISION { self::short(run) } else { run });
        let next = other.find(is_hex).unwrap_or(other.len());
        short.push_str(&other[..next]);
        rest = &other[next..];
    }
    short
}

/// Where the second version begins to differ, at the start of a number. That part is what is new.
pub fn first_difference(before: &str, after: &str) -> usize {
    let same = before.bytes().zip(after.bytes()).take_while(|(a, b)| a == b).count();
    let start =
        after.as_bytes()[..same].iter().rposition(|byte| b".-, ".contains(byte)).map_or(0, |at| at + 1);
    if after.is_char_boundary(start) { start } else { 0 }
}

/// What a version of NixOS is called without the date and the revision that belong to it.
pub fn release(version: &str) -> String {
    version.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// With a capital letter at the start.
pub fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map_or_else(String::new, |first| first.to_uppercase().collect::<String>() + letters.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_has_no_whole_revision() {
        assert_eq!(version("3.0.0-rd5e2256d571b3ef66fb6d9b5b64b3c5a0a6f5d10"), "3.0.0-rd5e2256");
        assert_eq!(version("d5e2256d571b3ef66fb6d9b5b64b3c5a0a6f5d10-b1"), "d5e2256-b1");
        for same in ["", "0-unstable-2026-05-03", "20260216120000", "26.11.20260902.3ed67ec", "5.3p15 ä"] {
            assert_eq!(version(same), same);
        }
    }

    #[test]
    fn numbers_have_the_right_words() {
        assert_eq!((count(6, "day"), count(2, "entry")), ("6 days".into(), "2 entries".into()));
        assert_eq!((count(1, "entry"), count(3, "entry")), ("1 entry".into(), "3 entries".into()));
        assert_eq!(length(7200), "2 hours");
        assert_eq!(length(20 * 86_400), "2 weeks");
        assert_eq!((span(59), span(11_520)), ("0 min".into(), "3 hours, 12 min".into()));
        assert_eq!((span(90_000), span(172_800)), ("1 day, 1 hour".into(), "2 days".into()));
        let spans = [24, 60, 150, 12_060, 90_000, 180_000].map(short_span);
        assert_eq!(spans, ["24 s", "1 min", "2 min 30 s", "3 h 21 min", "1 day 1 h", "2 days 2 h"]);
        assert_eq!((thousands(204), thousands(1_204_000)), ("204".into(), "1,204,000".into()));
        assert_eq!(part_of(9_400_000_000, 32_000_000_000, size), "9.4 / 32.0 GB");
        assert_eq!(part_of(900_000_000, 32_000_000_000, size), "900.0 MB / 32.0 GB");
        assert_eq!(share(6_200_000_000, 20_100_000_000), "6.2 of 20.1 GB");
        assert_eq!(share(620_000_000, 20_100_000_000), "0.6 of 20.1 GB");
        assert_eq!(share(5, 5), "5 of 5 bytes");
        assert_eq!(memory_of(3 << 30, 32 << 30), "3.0 / 32 GiB");
        assert_eq!(memory_of(700 << 20, 16 << 30), "0.7 / 16 GiB");
        assert_eq!(memory_of(100 << 20, 512 << 20), "100 / 512 MiB");
        assert_eq!([3 << 30, 410 << 20, 9 << 10].map(memory), ["3.0 GiB", "410 MiB", "9 KiB"]);
        let rates = [12.0, 90_600.0, 1.2e6, 1.614e8, 2.6e9].map(rate);
        assert_eq!(rates, ["0 kB/s", "91 kB/s", "1.2 MB/s", "161 MB/s", "2.6 GB/s"]);
        assert_eq!((growth(0), growth(-2_000_000)), (String::new(), "−2.0 MB".into()));
        assert_eq!(release("27.05.20261216.23bf328"), "27.05");
    }

    #[test]
    fn sizes_have_one_digit_after_the_point() {
        let sizes = [0, 1, 999, 1_500, 410_000_000, 3_250_000_000].map(size);
        assert_eq!(sizes, ["0 bytes", "1 byte", "999 bytes", "1.5 kB", "410.0 MB", "3.2 GB"]);
    }

    #[test]
    fn moments_have_a_day() {
        assert!(moment(now() - 86_400).starts_with("Yesterday, "));
        assert!(date(1_797_422_400).contains(" Dec 2026, "));
        assert!(moment(now()).starts_with("Today, "));
        assert!(!moment(0).contains("day"));
    }

    #[test]
    fn only_the_new_part_of_a_version() {
        for (before, after, new) in [
            ("1.4.7", "1.4.8", "8"),
            ("1.9", "1.10", "10"),
            ("155.0", "162.0.1", "162.0.1"),
            ("1", "1.2", "1.2"),
        ] {
            assert_eq!(&after[first_difference(before, after)..], new, "{before} {after}");
        }
    }
}
