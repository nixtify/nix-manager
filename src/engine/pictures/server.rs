//! Asks the search page of NixOS. Its server wants the name and the password that the page gives to everybody who opens
//! it. Both are read from there and never shown: not in an error, and not in the arguments of a process.

use std::{path::PathBuf, process::Command};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Look;
use crate::engine::{details::LANGUAGES, explain::Problem, place, run};

pub(super) const HOST: &str = "https://search.nixos.org";
/// Packages in one answer. The server gives no more.
const PAGE: usize = 10_000;
/// There are five pages. Answers that never end do not fill the memory.
const MOST: usize = 40;
/// Bytes of one answer. The usual ones have two millions.
const LARGEST: u32 = 64_000_000;
/// What curl says about an answer that ends in the middle or takes too long.
const BROKEN: [&str; 4] = ["curl: (18)", "curl: (28)", "curl: (56)", "curl: (92)"];

/// How to get in. It has no `Debug`, so that it is never written by accident.
#[derive(PartialEq, Serialize, Deserialize)]
struct Key {
    backend: String,
    user: String,
    password: String,
    /// The number in the names of the lists. It changes with their form.
    schema: u32,
}

/// Why there is no answer.
enum Trouble {
    /// The key is an old one, or there is no such list.
    Refused,
    Other(anyhow::Error),
}

impl Trouble {
    fn into_error(self) -> anyhow::Error {
        match self {
            Self::Refused => no_answer(false).into(),
            Self::Other(error) => error,
        }
    }
}

fn file() -> PathBuf {
    place::cache("pictures-key.json")
}

/// Everything that has a picture, by its attribute. `None` if the server knows nothing about this channel.
pub(super) fn looks(channel: &str) -> Result<Option<Vec<(String, Look)>>> {
    let ask = |key: &Key| match pages(key, channel) {
        Ok(looks) => Ok(Some(looks)),
        Err(Trouble::Refused) => Ok(None),
        Err(Trouble::Other(error)) => Err(error),
    };
    let known = place::recall::<Key>(&file());
    if let Some(looks) = known.as_ref().map(ask).transpose()?.flatten() {
        return Ok(Some(looks));
    }
    let key = Key::read()?;
    if known.as_ref() == Some(&key) {
        return Ok(None);
    }
    place::remember(&file(), &key)?;
    ask(&key)
}

fn pages(key: &Key, channel: &str) -> Result<Vec<(String, Look)>, Trouble> {
    let (mut looks, mut last) = (Vec::new(), None);
    for _ in 0..MOST {
        let hits = hits(&key.ask(channel, &question(last.as_ref()))?).map_err(Trouble::Other)?;
        looks.extend(hits.iter().map(|hit| &hit["_source"]).filter_map(|package| {
            Some((package["package_attr_name"].as_str()?.to_string(), Look::of(package)?))
        }));
        last = hits.last().map(|hit| hit["sort"].clone());
        if hits.len() < PAGE {
            break;
        }
    }
    Ok(looks)
}

/// All programs after the last one, and only what is needed of them. Libraries of a language are most of the packages and
/// have no pictures. The server cannot look for those that have some.
fn question(last: Option<&Value>) -> String {
    let libraries = format!("({})[A-Za-z0-9]*Packages.*", LANGUAGES.join("|"));
    let mut question = json!({
        "size": PAGE,
        "sort": ["package_attr_name"],
        "track_total_hits": false,
        "_source": [
            "package_attr_name",
            "package_pname",
            "package_desktop_icons",
            "package_desktop_entries.desktopName",
            "package_desktop_entries.icon",
            "package_desktop_entries.noDisplay",
            "package_screenshots.largeFile",
            "package_screenshots.caption",
        ],
        "query": { "bool": {
            "filter": [{ "term": { "type": "package" } }],
            "must_not": [{ "regexp": { "package_attr_set": libraries } }],
        } },
    });
    if let Some(last) = last {
        question["search_after"] = last.clone();
    }
    question.to_string()
}

fn hits(answer: &str) -> Result<Vec<Value>> {
    let mut answer: Value =
        serde_json::from_str(answer).context("The list of pictures looks different than expected")?;
    // The server leaves out what is empty.
    match answer["hits"]["hits"].take() {
        Value::Array(hits) => Ok(hits),
        _ => Ok(Vec::new()),
    }
}

impl Key {
    /// Finds it as a browser does: the page names a script, and the script has it.
    fn read() -> Result<Self> {
        let page = get("/").map_err(Trouble::into_error)?;
        for script in scripts(&page) {
            if let Some(key) = Self::find(&get(&script).map_err(Trouble::into_error)?) {
                return Ok(key);
            }
        }
        let problem = Problem::new("The search page of NixOS has changed", "");
        Err(problem.because("The pictures are not found on it any more.").into())
    }

    fn find(script: &str) -> Option<Self> {
        let value = |name: &str| {
            let (_, rest) = script.split_once(&format!("{name}:"))?;
            let rest = rest.strip_prefix("parseInt(").unwrap_or(rest).strip_prefix('"')?;
            let value = &rest[..rest.find('"')?];
            (!value.is_empty() && is_plain(value)).then(|| value.to_string())
        };
        Some(Self {
            backend: value("elasticsearchUrl").filter(|path| path.starts_with('/'))?,
            user: value("elasticsearchUsername")?,
            password: value("elasticsearchPassword")?,
            schema: value("elasticsearchMappingSchemaVersion")?.parse().ok()?,
        })
    }

    fn ask(&self, channel: &str, question: &str) -> Result<String, Trouble> {
        let Self { backend, user, password, schema } = self;
        let filter = "filter_path=hits.hits._source,hits.hits.sort";
        answer(&[
            ("url", &format!("{HOST}{backend}/latest-{schema}-{channel}/_search?{filter}")),
            ("user", &format!("{user}:{password}")),
            ("header", "Content-Type: application/json"),
            ("data", question),
        ])
    }
}

/// Whether a text from the internet can become a part of an address.
fn is_plain(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"/-_.".contains(&byte))
}

/// The scripts of the page that lie on the same server. The one that matters is called "index".
fn scripts(page: &str) -> Vec<String> {
    let is_own = |path: &&str| {
        path.starts_with('/') && !path.starts_with("//") && path.ends_with(".js") && is_plain(path)
    };
    let paths = page.split("src=\"").skip(1).filter_map(|rest| rest.split('"').next());
    let mut scripts: Vec<String> = paths.filter(is_own).take(8).map(str::to_string).collect();
    scripts.sort_by_key(|path| !path.contains("/index"));
    scripts
}

fn get(path: &str) -> Result<String, Trouble> {
    answer(&[("url", &format!("{HOST}{path}"))])
}

/// One request. Everything about it goes through a pipe, because everybody on this computer can read arguments.
fn answer(request: &[(&str, &str)]) -> Result<String, Trouble> {
    let ask = || {
        let mut command = curl();
        command.args(["--compressed", "--max-time", "60", "--max-filesize", &LARGEST.to_string()]);
        run::read_with(command, &config(request)).map_err(|error| error.to_string())
    };
    // That happens now and then with long answers, and once more is enough.
    let is_broken = |words: &String| BROKEN.iter().any(|code| words.contains(code));
    let answer = ask().or_else(|words| if is_broken(&words) { ask() } else { Err(words) });
    // What curl says can name the request, so nobody else gets to see it.
    answer.map_err(|words| {
        let is = |codes: [u32; 2]| codes.iter().any(|code| words.contains(&format!("error: {code}")));
        if is([401, 404]) { Trouble::Refused } else { Trouble::Other(no_answer(is([403, 429])).into()) }
    })
}

/// It reads what to do from its input. There is no `--location`, so it never goes to another server.
pub(super) fn curl() -> Command {
    let mut command = Command::new("curl");
    // Not even the version of curl is anybody's business.
    command.args(["--silent", "--show-error", "--fail", "--proto", "=https", "--user-agent", "curl"]);
    command.args(["--connect-timeout", "10", "--config", "-"]);
    run::clean(&mut command);
    command
}

pub(super) fn no_answer(is_too_much: bool) -> Problem {
    if is_too_much {
        return Problem::new("The search page of NixOS gives no more pictures for now", "")
            .because("It was asked for too many of them in a short time.");
    }
    Problem::new("The search page of NixOS does not answer", "")
}

/// The input for curl, with one option in each line.
pub(super) fn config(options: &[(&str, &str)]) -> String {
    let line = |(name, value): &(&str, &str)| {
        let value =
            value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r");
        format!("{name} = \"{value}\"\n")
    };
    options.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = r#"e(1);let n={flags:{elasticsearchMappingSchemaVersion:parseInt("7"),elasticsearchUrl:"/backend",elasticsearchUsername:"visitor",elasticsearchPassword:"open",nixosChannels:1}}"#;

    #[test]
    fn the_page_says_how_to_get_in() {
        let page = r#"<script defer src="/static/js/779.0a.js"></script><script src="https://example.org/x.js">
            </script><script src="//example.org/y.js"></script><script src="/static/js/index.23.js"></script>"#;
        assert_eq!(scripts(page), ["/static/js/index.23.js", "/static/js/779.0a.js"]);
        let key = Key::find(SCRIPT).unwrap();
        assert_eq!(
            (&*key.backend, &*key.user, &*key.password, key.schema),
            ("/backend", "visitor", "open", 7)
        );
        // Nothing that could be another server, or another option of curl.
        for (from, to) in [
            ("\"/backend\"", "\"https://example.org\""),
            ("\"open\"", "\"a\\\"b\""),
            ("\"7\"", "\"seven\""),
            ("elasticsearchUsername", "name"),
        ] {
            assert!(Key::find(&SCRIPT.replace(from, to)).is_none(), "{to}");
        }
    }

    #[test]
    fn what_curl_reads_stays_one_option() {
        let text = config(&[("data", "{\"a\\b\"}\nuser = \"x\""), ("url", "https://a")]);
        assert_eq!(text, "data = \"{\\\"a\\\\b\\\"}\\nuser = \\\"x\\\"\"\nurl = \"https://a\"\n");
    }

    #[test]
    fn answers_of_the_server() {
        let answer = r#"{"hits":{"hits":[{"_source":{"package_attr_name":"gimp"},"sort":["gimp"]}]}}"#;
        let found = hits(answer).unwrap();
        assert_eq!(found[0]["_source"]["package_attr_name"], "gimp");
        assert!(hits("{}").unwrap().is_empty() && hits("<html>").is_err());
        let next: Value = serde_json::from_str(&question(Some(&found[0]["sort"]))).unwrap();
        assert_eq!(next["search_after"], json!(["gimp"]));
        assert!(question(None).contains("|python|"));
    }

    /// Asks the real server: `cargo test -- --ignored real_pictures --nocapture`.
    #[test]
    #[ignore = "needs the internet"]
    fn real_pictures() {
        let key = Key::read().unwrap();
        let start = std::time::Instant::now();
        let looks = pages(&key, "nixos-unstable").ok().unwrap();
        println!("{} packages with pictures in {:?}", looks.len(), start.elapsed());
        assert!(looks.iter().any(|(name, look)| name == "gimp" && look.shots.len() > 1));
        assert!(matches!(pages(&key, "nixos-1.11"), Err(Trouble::Refused)));
    }
}
