//! Numbers of the computer as text. Every number has its unit.

use crate::ui::words::{memory, thousands};

/// "2.9 %", or "35 %". Small ones have a decimal, because that is where most programs are.
pub fn percent(part: f64) -> String {
    let percent = part * 100.0;
    if percent < 0.05 {
        "0 %".into()
    } else if percent < 9.95 {
        format!("{percent:.1} %")
    } else {
        format!("{percent:.0} %")
    }
}

pub fn degrees(degrees: f64) -> String {
    format!("{degrees:.0} °C")
}

pub fn watts(watts: f64) -> String {
    format!("{watts:.0} W")
}

pub fn gigahertz(hertz: f64) -> String {
    format!("{:.1} GHz", hertz / 1e9)
}

/// "2,386 MHz"
pub fn megahertz(hertz: f64) -> String {
    format!("{} MHz", thousands((hertz / 1e6).round() as usize))
}

/// "8.0 GiB" is "8 GiB" on a scale.
pub fn whole_bytes(bytes: f64) -> String {
    memory(bytes as u64).replace(".0 ", " ")
}

pub fn rate(bytes: f64) -> String {
    crate::ui::words::rate(bytes)
}

/// From how many degrees on something is too hot. It slows itself down at its limit, and close to that it is worth to
/// know. Without a known limit, it is the one that most have.
pub fn hot(limit: Option<f64>) -> f64 {
    limit.unwrap_or(95.0) - 5.0
}

/// How much of the time programs had to wait for something in the last ten seconds, for a row in a large pane.
pub fn waiting(part: Option<f64>) -> Option<(String, String, bool)> {
    part.map(|part| ("programs had to wait".into(), percent(part), false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_have_units() {
        assert_eq!(
            [0.0, 0.0004, 0.029, 0.0994, 0.0996, 1.0].map(percent),
            ["0 %", "0 %", "2.9 %", "9.9 %", "10 %", "100 %"]
        );
        assert_eq!((gigahertz(5.08e9), megahertz(2.3864e9)), ("5.1 GHz".into(), "2,386 MHz".into()));
        assert_eq!((whole_bytes(8.0 * 1024f64.powi(3)), degrees(52.6)), ("8 GiB".into(), "53 °C".into()));
        assert_eq!((hot(None), hot(Some(110.0))), (90.0, 105.0));
    }
}
