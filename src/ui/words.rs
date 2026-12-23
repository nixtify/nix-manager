//! Numbers and times as people say them.

use gtk::glib;

use crate::engine::check::now;

pub fn size(bytes: u64) -> String {
    glib::format_size(bytes).replace('\u{a0}', " ")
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
    let (start, end) = one.strip_suffix('y').filter(is_short).map_or((one, "s"), |start| (start, "ies"));
    match number {
        1 => format!("1 {one}"),
        _ => format!("{number} {start}{end}"),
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

/// "16 Dec 2026, 14:05"
pub fn date(time: i64) -> String {
    let format = |time: glib::DateTime| time.format("%-d %b %Y, %H:%M");
    glib::DateTime::from_unix_local(time).and_then(format).map(|text| text.to_string()).unwrap_or_default()
}

/// "16 Dec, 14:05", or only "16 Dec", for places with little room.
pub fn short_date(time: i64, has_time: bool) -> String {
    let format = |date: glib::DateTime| date.format(if has_time { "%-d %b, %H:%M" } else { "%-d %b" });
    glib::DateTime::from_unix_local(time).and_then(format).map(|text| text.to_string()).unwrap_or_default()
}

/// The first letters of a revision, which are enough to tell it apart.
pub fn short(revision: &str) -> &str {
    revision.get(..7).unwrap_or(revision)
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
    fn numbers_have_the_right_words() {
        assert_eq!((count(6, "day"), count(2, "entry")), ("6 days".into(), "2 entries".into()));
        assert_eq!((count(1, "entry"), count(3, "entry")), ("1 entry".into(), "3 entries".into()));
        assert_eq!(length(7200), "2 hours");
        assert_eq!(length(20 * 86_400), "2 weeks");
        assert_eq!((growth(0), growth(-2_000_000)), (String::new(), "−2.0 MB".into()));
        assert_eq!(release("27.05.20261216.23bf328"), "27.05");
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
