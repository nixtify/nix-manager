//! Why nothing seems to happen: another program is in the way, a server wants a break, or nobody says anything. Without
//! that, a job that waits looks like one that is broken.

use std::time::{Duration, Instant};

use super::{known, nixlog};

/// A shorter wait is over before anybody has read about it.
const SHORT: Duration = Duration::from_secs(2);
/// Downloads never stand still for that long without a reason.
const STILL: Duration = Duration::from_secs(20);
/// Some builds say nothing for a long time, and that is fine.
const QUIET: Duration = Duration::from_secs(180);
/// How much is shown of the last words.
const WORDS: usize = 80;

/// What Nix says when it has to wait, and what that means.
const WAITS: &[(&str, &str)] = &[
    ("waiting for a machine to build", "Waiting for a computer that can build this"),
    ("waiting for a free build user", "Waiting until other builds are done"),
    ("waiting for lock on", PROGRAM),
    ("waiting for exclusive access", PROGRAM),
    ("waiting for the big ", PROGRAM),
    ("waiting for auto-GC", "Waiting until Nix has made some room"),
];
const PROGRAM: &str = "Waiting for another program that uses Nix";

/// Keeps track of when something was heard for the last time, and what it was.
#[derive(Debug, Default)]
pub struct Silence {
    /// Nothing as long as no command runs.
    heard: Option<Instant>,
    /// When the last bytes arrived.
    arrived: Option<Instant>,
    /// The last line of a build.
    words: String,
    /// What Nix waits for, each with the number that it gave to it. Zero ends with the next thing that it says.
    waits: Vec<(u64, Instant, &'static str)>,
    /// The server that is asked again, and when.
    retry: Option<(String, Instant)>,
}

/// The meaning of a text, if it says that Nix waits.
fn meaning(text: &str) -> Option<&'static str> {
    if text.starts_with("SQLite database '") && text.contains("' is busy") {
        return Some(PROGRAM);
    }
    WAITS.iter().find(|(start, _)| text.starts_with(start)).map(|(_, meaning)| *meaning)
}

impl Silence {
    /// The program said something, whatever it was.
    pub fn end(&mut self) {
        self.heard = Some(Instant::now());
        self.waits.retain(|(id, ..)| *id != 0);
    }

    pub fn arrive(&mut self) {
        self.arrived = Some(Instant::now());
        self.retry = None;
    }

    pub fn words(&mut self, name: &str, text: &str) {
        self.words = format!("{name}: {text}").chars().take(WORDS).collect();
    }

    /// Reads a message of Nix. The answer is whether it says that something has to wait.
    pub fn read(&mut self, id: u64, text: &str) -> bool {
        let text = text.trim_start_matches("warning: ").trim_start_matches("error: ");
        if let Some((server, pause)) = retry(text) {
            self.retry = Some((server.to_string(), Instant::now() + pause));
            return false;
        }
        let Some(meaning) = meaning(text) else { return false };
        self.waits.push((id, Instant::now(), meaning));
        true
    }

    /// What Nix has given a number to is over.
    pub fn is_over(&mut self, id: u64) {
        self.waits.retain(|(other, ..)| *other != id);
    }

    /// What to say about it, if it is worth a word. `is_busy` means that something is built or downloaded meanwhile, and
    /// `is_loading` that something of it is downloaded.
    pub fn sentence(&self, now: Instant, is_busy: bool, is_loading: bool) -> Option<String> {
        let heard = now.saturating_duration_since(self.heard?);
        if let Some((server, time)) = &self.retry {
            let left = time.saturating_duration_since(now);
            if left > Duration::ZERO {
                let left = nixlog::duration(left + Duration::from_secs(1));
                return Some(format!("{server} has trouble. The next try is in {left}"));
            }
        }
        let wait = self.waits.iter().find(|(_, since, _)| now.saturating_duration_since(*since) > SHORT);
        if let Some((.., meaning)) = wait.filter(|_| !is_busy) {
            return Some((*meaning).into());
        }
        let still =
            self.arrived.map(|time| now.saturating_duration_since(time)).filter(|still| *still > STILL);
        if let Some(still) = still.filter(|_| is_loading && heard > STILL) {
            return Some(format!("Nothing has arrived for {}", nixlog::duration(still)));
        }
        (heard > QUIET).then(|| {
            let quiet = nixlog::duration(heard);
            let words = if self.words.is_empty() {
                String::new()
            } else {
                format!(". The last was “{}”", self.words)
            };
            format!("Nothing heard for {quiet}{words}")
        })
    }
}

/// "unable to download 'https://…': …; retrying in 12000 ms (attempt 3/5)", if that takes long enough to tell.
fn retry(text: &str) -> Option<(&str, Duration)> {
    let (what, rest) = text.rsplit_once("; retrying in ")?;
    let time = Duration::from_millis(rest.split_once(" ms")?.0.parse().ok()?);
    let address = what.split_once('\'')?.1.split_once('\'')?.0;
    (time > SHORT).then(|| (known::host(address), time))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seconds(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    #[test]
    fn somebody_else_is_in_the_way() {
        let mut silence = Silence::default();
        let start = Instant::now();
        silence.end();
        assert!(!silence.read(1, "building something"));
        assert!(silence.read(7, "waiting for lock on '/nix/store/x-mpv-0.42'"));
        let after =
            |silence: &Silence, count, is_busy| silence.sentence(start + seconds(count), is_busy, false);
        assert_eq!(after(&silence, 1, false), None);
        assert_eq!(after(&silence, 5, false).as_deref(), Some(PROGRAM));
        // Something else is built in the meantime.
        assert_eq!(after(&silence, 5, true), None);
        silence.end();
        assert_eq!(after(&silence, 5, false).as_deref(), Some(PROGRAM));
        silence.is_over(7);
        assert_eq!(after(&silence, 5, false), None);
        // This one has no number, so it ends with the next word.
        assert!(silence.read(0, "waiting for the big Nix store lock..."));
        assert_eq!(after(&silence, 5, false).as_deref(), Some(PROGRAM));
        silence.end();
        assert_eq!(after(&silence, 5, false), None);
        assert!(silence.read(0, "warning: SQLite database '/nix/var/nix/db/db.sqlite' is busy"));
    }

    #[test]
    fn a_server_wants_a_break() {
        let mut silence = Silence::default();
        let start = Instant::now();
        silence.end();
        let text = |time: u32| {
            format!(
                "unable to download 'https://cache.nixos.org/x': HTTP error 429; retrying in {time} ms (attempt 1/5)"
            )
        };
        silence.read(0, &text(300));
        assert_eq!(silence.sentence(start, true, true), None);
        silence.read(0, &text(12_000));
        let sentence = silence.sentence(start + seconds(2), true, true).unwrap();
        assert!(sentence.starts_with("cache.nixos.org has trouble. The next try is in 1"), "{sentence}");
        assert_eq!(silence.sentence(start + seconds(13), true, true), None);
    }

    #[test]
    fn nobody_says_anything() {
        let mut silence = Silence::default();
        let start = Instant::now();
        // No command runs, and somebody may take a long time for a password.
        assert_eq!(silence.sentence(start + seconds(999), false, false), None);
        silence.end();
        silence.arrive();
        silence.words("mpv", "[12/400] Compiling");
        assert_eq!(silence.sentence(start + seconds(19), true, true), None);
        assert_eq!(silence.sentence(start + seconds(31), true, false), None);
        let still = silence.sentence(start + seconds(31), true, true).unwrap();
        assert!(still.starts_with("Nothing has arrived for "), "{still}");
        let quiet = silence.sentence(start + seconds(300), true, false).unwrap();
        assert!(
            quiet.starts_with("Nothing heard for ")
                && quiet.ends_with(". The last was “mpv: [12/400] Compiling”")
        );
    }
}
