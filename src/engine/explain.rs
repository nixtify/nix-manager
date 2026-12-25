//! Says what went wrong in a way that helps. Nix is thorough about that, but the one line that matters is hard to find.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::store;

/// Something that went wrong: what, what it means, and the lines that show it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Problem {
    pub title: String,
    pub advice: String,
    pub excerpt: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(&self.title)
    }
}

impl std::error::Error for Problem {}

impl Problem {
    pub fn new(title: impl Into<String>, advice: impl Into<String>) -> Self {
        Self { title: title.into(), advice: advice.into(), excerpt: String::new() }
    }

    /// Any error as something that can be shown.
    pub fn of(error: &anyhow::Error) -> Self {
        if let Some(problem) = error.downcast_ref::<Self>() {
            return problem.clone();
        }
        let chain: Vec<String> = error.chain().skip(1).map(ToString::to_string).collect();
        Self { title: error.to_string(), advice: String::new(), excerpt: chain.join("\n") }
    }
}

/// Collects what a command says until it is clear that it failed.
#[derive(Default)]
pub struct Failure {
    messages: Vec<String>,
    builds: Vec<(String, Vec<String>)>,
}

impl Failure {
    pub fn say(&mut self, text: &str) {
        if self.messages.len() < 200 {
            self.messages.push(plain(text));
        }
    }

    /// Keeps the last lines of a build. Only a few builds end shortly before a failure.
    pub fn remember_build(&mut self, path: &str, lines: Vec<String>) {
        if self.builds.len() == 24 {
            self.builds.remove(0);
        }
        self.builds.push((path.to_string(), lines));
    }

    pub fn explain(self) -> Problem {
        let all = self.messages.join("\n");
        let has = |words: &[&str]| words.iter().any(|word| all.contains(word));

        if has(&["No space left on device"]) {
            return Problem {
                title: "The disk is full".into(),
                advice: "Free some space on the page Storage, then try again.".into(),
                excerpt: line_with(&all, "No space left on device"),
            };
        }
        if has(&[
            "Could not resolve host",
            "Couldn't resolve host",
            "Failed to connect",
            "Network is unreachable",
            "Resolving timed out",
            "Temporary failure in name resolution",
        ]) {
            return Problem {
                title: "There is no connection to the internet".into(),
                advice: "Nothing was changed. Try again when you are online.".into(),
                excerpt: String::new(),
            };
        }
        if has(&["API rate limit", "HTTP error 429"]) {
            return Problem::new(
                "GitHub wants a break",
                "There were too many questions in a short time. Try again in an hour.",
            );
        }
        if has(&["hash mismatch in fixed-output derivation"]) {
            return Problem {
                title: "A download is not what it should be".into(),
                advice:
                    "Its checksum in the configuration does not fit. Usually this is fixed upstream soon."
                        .into(),
                excerpt: lines_with(&all, &["hash mismatch", "specified:", "got:"]),
            };
        }
        if let Some(path) = self.messages.iter().find_map(|text| {
            text.contains("builder failed").then(|| text.split('\'').find(|part| part.ends_with(".drv")))?
        }) {
            let (name, version) = store::split_name(path);
            let version = version.trim_end_matches(".drv");
            let lines = self.builds.iter().rev().find(|(build, _)| build == path);
            let lines = lines.map(|(_, lines)| lines.as_slice()).unwrap_or_default();
            let start = lines.len().saturating_sub(12);
            return Problem {
                title: format!(
                    "{} could not be built",
                    format!("{} {version}", name.trim_end_matches(".drv")).trim()
                ),
                advice: "Your system stays as it is. Often the next update brings a version that works."
                    .into(),
                excerpt: lines[start..].join("\n").trim().to_string(),
            };
        }
        if let Some(text) = after(&all, "Failed assertions:") {
            return Problem {
                title: "The configuration contradicts itself".into(),
                advice: "NixOS checks for combinations that cannot work and found one.".into(),
                excerpt: text,
            };
        }
        if has(&["has an unfree license", "is marked as insecure", "is marked as broken"]) {
            let reason = if has(&["unfree license"]) {
                "is not free software, and the configuration does not allow that"
            } else if has(&["marked as insecure"]) {
                "has known security holes"
            } else {
                "is marked as broken"
            };
            let name = all
                .lines()
                .find(|line| line.contains("Refusing to evaluate") || line.contains("Package ‘"))
                .and_then(|line| line.split(['‘', '’', '\'']).nth(1))
                .unwrap_or("A package");
            return Problem {
                title: format!("{name} {reason}"),
                advice: "NixOS refuses to use it until the configuration says otherwise.".into(),
                excerpt: String::new(),
            };
        }
        if has(&["does not provide attribute"]) {
            return Problem {
                title: "The configuration has nothing under this name".into(),
                advice: "Look at the folder and the computer on the page Settings.".into(),
                excerpt: line_with(&all, "does not provide attribute"),
            };
        }
        // The last "error:" is the cause. Everything before it only says how Nix got there.
        let cause = all.rfind("error:").map(|at| &all[at + "error:".len()..]).unwrap_or(&all).trim();
        let mut lines = cause.lines();
        let title = lines.next().unwrap_or_default().trim();
        let rest: Vec<&str> =
            lines.map(|line| line.strip_prefix("       ").unwrap_or(line)).take(10).collect();
        let is_long = title.chars().count() > 110;
        Problem {
            title: match () {
                () if title.is_empty() => "Nix stopped without a reason".into(),
                () if is_long => "The configuration has a mistake".into(),
                () => capital(title),
            },
            advice: if rest.iter().any(|line| line.trim_start().starts_with("at ")) {
                "The configuration has a mistake at this place. Your system stays as it is.".into()
            } else {
                String::new()
            },
            excerpt: if is_long {
                cause.lines().take(12).collect::<Vec<_>>().join("\n")
            } else {
                rest.join("\n")
            }
            .trim_end()
            .to_string(),
        }
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map_or_else(String::new, |first| first.to_uppercase().collect::<String>() + letters.as_str())
}

fn line_with(text: &str, word: &str) -> String {
    text.lines().find(|line| line.contains(word)).unwrap_or_default().trim().to_string()
}

fn lines_with(text: &str, words: &[&str]) -> String {
    let fits = |line: &&str| words.iter().any(|word| line.contains(word));
    text.lines().filter(fits).map(str::trim).collect::<Vec<_>>().join("\n")
}

fn after(text: &str, word: &str) -> Option<String> {
    let (_, rest) = text.split_once(word)?;
    let lines: Vec<&str> = rest.lines().map(str::trim).filter(|line| !line.is_empty()).take(8).collect();
    Some(lines.join("\n"))
}

/// Text without the colors that are meant for terminals.
pub fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '\u{1b}' => {
                match letters.next() {
                    Some('[') => {
                        for letter in letters.by_ref() {
                            if ('@'..='~').contains(&letter) {
                                break;
                            }
                        }
                    }
                    // Links and titles go until a bell or another escape.
                    Some(']') => {
                        while letters.next().is_some_and(|letter| letter != '\u{7}' && letter != '\\') {}
                    }
                    _ => {}
                }
            }
            // A line that was written over: only what is left at the end was visible.
            '\r' => {
                if letters.peek().is_some_and(|next| *next != '\n') {
                    plain.truncate(plain.rfind('\n').map_or(0, |at| at + 1));
                }
            }
            '\n' | '\t' => plain.push(letter),
            _ if letter.is_control() => {}
            _ => plain.push(letter),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn explain(text: &str) -> Problem {
        let mut failure = Failure::default();
        failure.say(text);
        failure.explain()
    }

    #[test]
    fn the_last_error_counts() {
        let problem = explain(
            "error:\n       … while calling the 'seq' builtin\n         at /nix/x.nix:1:1:\n\n       \
             error: undefined variable 'nosuchthing'\n       at /home/a/packages.nix:1:35:\n            1| pkgs: [ x ]",
        );
        assert_eq!(problem.title, "Undefined variable 'nosuchthing'");
        assert!(problem.advice.contains("mistake") && problem.excerpt.starts_with("at /home/a/packages.nix"));
    }

    #[test]
    fn common_causes() {
        assert_eq!(explain("error: writing to file: No space left on device").title, "The disk is full");
        assert!(explain("unable to download: Could not resolve host: cache").title.contains("no connection"));
        let problem =
            explain("error:\n       Failed assertions:\n       - Only one of a and b\n       - Second");
        assert_eq!(problem.excerpt, "- Only one of a and b\n- Second");
        assert_eq!(explain("").title, "Nix stopped without a reason");
    }

    #[test]
    fn text_without_colors() {
        assert_eq!(plain("\u{1b}[31;1merror:\u{1b}[0m a\r\nold\rnew\u{1b}]8;;x\u{7}!"), "error: a\nnew!");
    }
}
