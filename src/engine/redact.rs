//! Takes out what must not be kept, and what nobody else should read. It rather takes out too much than too little.

use std::{
    collections::BTreeMap,
    env, fs,
    net::{Ipv4Addr, Ipv6Addr},
    ops::Range,
};

use super::{facts, known};

const GONE: &str = "[removed]";

/// How tokens and hashes of passwords begin, and how many letters follow at least. Here and below, everything is in
/// small letters.
const TOKENS: [(&str, usize); 51] = [
    ("ghp_", 1),
    ("gho_", 1),
    ("ghu_", 1),
    ("ghs_", 1),
    ("ghr_", 1),
    ("github_pat_", 1),
    ("glpat-", 1),
    ("glptt-", 1),
    ("gldt-", 1),
    ("glrt-", 1),
    ("glft-", 1),
    ("glsoat-", 1),
    ("glffct-", 1),
    ("gloas-", 1),
    ("glcbt-", 1),
    ("gr1348941", 1),
    ("glsa_", 1),
    ("xoxb-", 1),
    ("xoxp-", 1),
    ("xoxe-", 1),
    ("xoxe.", 1),
    ("xapp-", 1),
    ("tskey-", 1),
    ("dckr_pat_", 1),
    ("atatt3x", 1),
    ("sk_live_", 1),
    ("sk_test_", 1),
    ("rk_live_", 1),
    ("ops_eyj", 1),
    ("age-secret-key-", 1),
    ("hooks.slack.com/services/", 1),
    ("discord.com/api/webhooks/", 1),
    ("discordapp.com/api/webhooks/", 1),
    ("$argon2", 1),
    ("$scrypt$", 1),
    ("$2a$", 1),
    ("$2b$", 1),
    ("$2y$", 1),
    ("$6$", 1),
    ("$7$", 1),
    ("$y$", 1),
    ("$gy$", 1),
    // These are words of their own as well, so only something long counts.
    ("$1$", 20),
    ("$5$", 40),
    ("aiza", 30),
    ("akia", 16),
    ("eyj", 20),
    ("hf_", 30),
    ("npm_", 36),
    ("pypi-", 40),
    ("sk-", 20),
];

/// Names that stand before something secret. Often they go on, as in `passwordFile` or `tokens`.
const KEYS: [&str; 14] = [
    "api-key",
    "api_key",
    "apikey",
    "credential",
    "passphrase",
    "passwd",
    "password",
    "preshared",
    "private-key",
    "private_key",
    "privatekey",
    "psk",
    "secret",
    "token",
];

/// Names that also mean other things. They only count alone, and with a value between quotes.
const SHORT: [&str; 3] = ["auth", "pass", "pin"];

/// Values that are no secret, whatever stands before them.
const HARMLESS: [&str; 11] =
    ["disabled", "enabled", "false", "n", "no", "none", "null", "ok", "true", "y", "yes"];

/// Names that stand before a whole line of secrets.
const LINES: [&str; 3] = ["access-tokens", "authorization", "cookie"];

/// Names that only mean something secret in an address, as in `?sig=…`. Longer ones can end like this.
const PARAMETERS: [&str; 4] = ["auth", "key", "sig", "signature"];

/// How a private key begins and ends. It has many lines, but never as many as this.
const KEY: (&str, &str) = ("-----begin", "-----end");
const KEY_LINES: usize = 200;

/// Addresses that everybody has. They say which source or cache has trouble.
const PUBLIC: [&str; 9] = [
    "github:nixos/",
    "github:nix-community/",
    "://github.com/nixos/",
    "://github.com/nix-community/",
    "://api.github.com/repos/nixos/",
    "://nixos.org",
    "://cache.nixos.org",
    "://channels.nixos.org",
    "://nix-community.cachix.org",
];

/// Servers that everybody knows, with all that are below them. Without the rest of the address, they say nothing about
/// anybody.
const SERVERS: [&str; 17] = [
    "codeberg.org",
    "crates.io",
    "freedesktop.org",
    "git.sr.ht",
    "github.com",
    "githubusercontent.com",
    "gitlab.com",
    "gnome.org",
    "gnu.org",
    "golang.org",
    "kde.org",
    "kernel.org",
    "nix-community.cachix.org",
    "nixos.org",
    "npmjs.org",
    "pypi.org",
    "pythonhosted.org",
];

/// What stands before an address.
const SCHEMES: [&str; 4] = ["://", "github:", "gitlab:", "sourcehut:"];

/// What stands before the name of another computer.
const HOSTS: [&str; 10] = [
    "authenticity of host ",
    "closed by ",
    "connect to ",
    "connect to host ",
    "connected to ",
    "connection to ",
    "permanently added ",
    "reset by ",
    "resolve host: ",
    "resolve hostname ",
];

/// What stands before the name of a person.
const PEOPLE: [&str; 7] = [
    "Logged in as ",
    "Logged in to github.com account ",
    "/per-user/",
    "Home Manager environment for ",
    "home-manager-generation-",
    "home-manager.users.",
    "/var/lib/systemd/linger/",
];

/// Names that say nothing about anybody.
const COMMON: [&str; 7] = ["root", "user", "nix", "nixos", "localhost", "git", "builder"];

/// A search for all secrets of one kind in a line in small letters.
type Finder = fn(&str) -> Vec<Range<usize>>;

const FINDERS: [Finder; 8] = [private_key, whole_line, tokens, shapes, logins, parameters, values, words];

/// Everything in a line that could be a secret, each with what stands before it.
pub fn suspects(line: &str) -> Vec<(&str, &str)> {
    let low = line.to_ascii_lowercase();
    let found = FINDERS.iter().flat_map(|find| find(&low));
    found.map(|range| (&line[..range.start], &line[range])).collect()
}

/// Takes out what opens a door: tokens, passwords, private keys, and what is needed to log in to an address.
pub fn secrets(text: &str) -> String {
    Secrets::default().take_out(text)
}

/// Does the same for a text that comes in parts, because a secret can begin in one and end in another.
#[derive(Default)]
pub struct Secrets {
    /// What is not over yet, under the name of the build that says it. Several of them talk at the same time.
    open: BTreeMap<String, Rest>,
    /// Whether the option that Nix has named last holds a secret. Its values follow in other lines.
    is_secret: bool,
}

/// What the next lines still have of something secret.
#[derive(Clone, Copy)]
enum Rest {
    /// The lines of a private key, and how many there can be.
    Key(usize),
    /// A value that stands alone below its name.
    Value,
    /// More of them, each with a "-" before it.
    List,
    /// A whole line of them.
    Line,
    /// Everything that is further to the right than this, as in `tokens = [`.
    Below(usize),
    /// The second half of a token, and how many letters it has at least.
    Token(usize),
    /// A password for `machine example.org`.
    Login,
}

impl Secrets {
    pub fn take_out(&mut self, text: &str) -> String {
        text.split_inclusive('\n').map(|line| self.without(line)).collect()
    }

    fn without(&mut self, line: &str) -> String {
        let (mut line, mut low) = (line.to_string(), line.to_ascii_lowercase());
        let build = builder(&low).to_string();
        let (first, mut open) = self.open.remove(&build).map_or((None, None), |rest| rest.of(&low));
        let value = self.definition(&low);
        if let Some(range) = first.or(value.clone()).filter(|range| !range.is_empty()) {
            line.replace_range(range, GONE);
            low = line.to_ascii_lowercase();
        }
        if value.is_some() {
            open = Some(Rest::Below(content(&low).start));
        }
        if let Some(rest) = open.or_else(|| Rest::after(&low)) {
            self.open.insert(build, rest);
        }
        for find in FINDERS {
            let found = find(&low);
            if !found.is_empty() {
                line = replace(&line, GONE, &found);
                low = line.to_ascii_lowercase();
            }
        }
        line
    }

    /// The value in "- In `flake.nix': value", if it is one of an option that holds a secret.
    fn definition(&mut self, low: &str) -> Option<Range<usize>> {
        if let Some((_, rest)) = low.split_once("option `") {
            let name = rest.split('\'').next().unwrap_or(rest);
            let last = name.rsplit('.').next().unwrap_or(name);
            self.is_secret = KEYS.iter().any(|key| name.contains(key)) || SHORT.contains(&last);
        }
        let text = content(low);
        if !self.is_secret || !low[text.clone()].starts_with("- in `") {
            return None;
        }
        let start = text.start + low[text.clone()].find("':")? + 2;
        Some(start + spaces(&low[start..text.end])..text.end)
    }
}

impl Rest {
    /// What a line has to be followed by.
    fn after(low: &str) -> Option<Self> {
        let text = content(low);
        if let Some(start) = low.find(KEY.0) {
            return (!private_key(low).is_empty() && !low[start..].contains(KEY.1))
                .then_some(Self::Key(KEY_LINES));
        }
        if let Some((name, start)) = signs(low).pop() {
            let value = low[start..text.end.max(start)].trim_start_matches(['\\', ' ']);
            let is_list = value.starts_with('[') && !value.contains(']');
            if is_list || (value.ends_with("''") && low[..start].ends_with(" =")) {
                return Some(Self::Below(text.start));
            }
            if value.is_empty() {
                return Some(if LINES.contains(&name) { Self::Line } else { Self::Value });
            }
        }
        if let Some((_, missing)) = token_starts(low).pop().filter(|(token, _)| token.end == text.end) {
            return Some(Self::Token(missing));
        }
        let is_login = ["machine ", "login "].iter().any(|word| low[text.clone()].starts_with(word));
        (is_login && !low.contains("password")).then_some(Self::Login)
    }

    /// What the line has of it, and what comes after that.
    fn of(self, low: &str) -> (Option<Range<usize>>, Option<Self>) {
        let place = content(low);
        let text = &low[place.clone()];
        let is_word = text.contains(is_of_name) && !text.contains(char::is_whitespace);
        match self {
            Self::Key(_) if text.contains(KEY.1) => (None, None),
            Self::Key(left) => {
                // In a comparison, each line has a sign before it.
                let is_of_key = |letter: char| letter.is_ascii_alphanumeric() || "+/=".contains(letter);
                let is_key = is_word && text.strip_prefix('-').unwrap_or(text).chars().all(is_of_key);
                (is_key.then_some(place), (left > 1).then_some(Self::Key(left - 1)))
            }
            Self::Value | Self::List => {
                let value = text.strip_prefix("- ").unwrap_or(text);
                let is_list = value.len() < text.len();
                let is_quoted = value.starts_with(['"', '\'']);
                let is_value =
                    is_quoted || value.contains(is_of_name) && !value.contains(char::is_whitespace);
                let is_value = is_value && !value.ends_with([':', '=', '{', '(']);
                let is_value = is_value && (is_list || matches!(self, Self::Value));
                let start = place.end - value.len();
                (is_value.then_some(start..place.end), (is_value && is_list).then_some(Self::List))
            }
            Self::Line => ((!text.is_empty()).then_some(place), None),
            Self::Below(_) if text.is_empty() => (None, Some(self)),
            Self::Below(edge) if place.start > edge => (Some(place), Some(self)),
            Self::Token(least) => {
                // Only the first letters of a token can be followed by anything.
                let is_rest = is_word
                    && text.chars().all(is_of_token)
                    && text.len() >= least
                    && (least == 1 || is_mixed(text));
                (is_rest.then_some(place), (is_rest && text.len() >= 20).then_some(Self::Token(0)))
            }
            Self::Login if text.starts_with("login ") => (None, Some(self)),
            Self::Login if text.starts_with("password ") => (Some(place.start + 9..place.end), None),
            Self::Below(_) | Self::Login => (None, None),
        }
    }
}

/// Somebody and a computer whose traces are taken out.
#[derive(Clone, Debug, Default)]
pub struct Person {
    pub home: String,
    /// Also those of everybody else who uses this computer.
    pub names: Vec<String>,
    pub computers: Vec<String>,
}

impl Person {
    /// Who runs this program, and where.
    pub fn here() -> Self {
        let user = env::var("USER").unwrap_or_default();
        let accounts = fs::read_to_string("/etc/passwd").unwrap_or_default();
        // SAFETY: Only reads a number.
        let account = facts::account(&accounts, &user, unsafe { libc::getuid() });
        let field = |at: usize| account.get(at).copied().unwrap_or_default();
        // The real name can have a room and a phone number behind it.
        let real = field(4).split(',').next().unwrap_or_default();
        let computer = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        let names = [field(0), real, &user].into_iter().chain(real.split_whitespace());
        Self {
            home: crate::paths::home().display().to_string(),
            names: names.map(str::to_string).chain(people(&accounts)).collect(),
            computers: vec![computer.trim().into()],
        }
    }
}

/// The names of everybody in the list of accounts. All other numbers belong to services.
fn people(accounts: &str) -> impl Iterator<Item = String> {
    let accounts = accounts.lines().map(|line| line.split(':').collect::<Vec<_>>());
    let people = accounts.filter(|parts| {
        parts.get(2).and_then(|id| id.parse().ok()).is_some_and(|id: u32| (1000..30_000).contains(&id))
    });
    people.flat_map(|parts| {
        let real = parts.get(4).and_then(|real| real.split(',').next());
        parts.first().copied().into_iter().chain(real).map(str::to_string).collect::<Vec<_>>()
    })
}

/// A text for other people, without secrets. If it says who the person is that asks, that goes too.
pub fn for_others(text: &str, person: Option<&Person>) -> String {
    person.map_or_else(|| secrets(text), |person| private(text, person))
}

/// Takes out everything that says who somebody is.
pub fn private(text: &str, person: &Person) -> String {
    let mut text = secrets(text);
    if person.home.len() > 1 {
        text = without_name(&text, &person.home, "~");
    }
    let edge = |letter: char| is_edge(letter) || letter == '=' || letter == ':';
    let mut people = named_after(&text, "/home/", |before| before.is_none_or(edge));
    people.extend(PEOPLE.iter().flat_map(|word| named_after(&text, word, |_| true)));
    people.extend(text.match_indices(".service").filter_map(|(at, _)| {
        let (_, name) =
            text[text[..at].trim_end_matches(is_of_name).len()..at].rsplit_once("home-manager-")?;
        Some(name.to_string())
    }));
    let systems = named_after(&text, "nixos-system-", |_| true);
    let systems = systems.iter().map(|name| without_version(name).to_string());
    let computers = named_after(&text, "nixosConfigurations.", |_| true).into_iter().chain(systems).collect();
    // What names a server once can name it again without the rest of its address.
    let mut hosts = hosts(&text);
    text = text.replace(&format!("://{GONE}@"), "://");
    text = text.split_inclusive(is_edge).map(|word| without_address(word, &mut hosts)).collect();
    hosts.retain(|host| !SERVERS.iter().any(|known| format!(".{host}").ends_with(&format!(".{known}"))));
    text = replace(&text, "[address]", &numbers(&text.to_ascii_lowercase()));
    text = without_names(text, [&person.names[..], &people].concat(), "[user]");
    text = without_names(text, [person.computers.clone(), computers].concat(), "[computer]");
    without_names(text, hosts, "[address]")
}

/// Puts something else in the place of parts of a text.
fn replace(text: &str, with: &str, parts: &[Range<usize>]) -> String {
    let mut parts = parts.to_vec();
    parts.sort_by_key(|part| part.start);
    let (mut new, mut at) = (String::with_capacity(text.len()), 0);
    for part in parts {
        // Two searches can find the same.
        if part.start >= at {
            new.push_str(&text[at..part.start]);
            new.push_str(with);
            at = part.end;
        }
    }
    new.push_str(&text[at..]);
    new
}

fn is_of_name(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || letter == '-' || letter == '_'
}

fn is_of_token(letter: char) -> bool {
    is_of_name(letter) || "./+=$~".contains(letter)
}

fn is_edge(letter: char) -> bool {
    letter.is_whitespace() || "'\"`«»<>()[]{},;".contains(letter)
}

/// Words of a language have no numbers in them.
fn is_mixed(text: &str) -> bool {
    text.contains(|letter: char| letter.is_ascii_digit())
        && text.contains(|letter: char| letter.is_ascii_alphabetic())
}

/// The length of the first part of a text, in which all letters are like this.
fn length(text: &str, is_like: impl Fn(char) -> bool) -> usize {
    text.find(|letter| !is_like(letter)).unwrap_or(text.len())
}

fn spaces(text: &str) -> usize {
    text.len() - text.trim_start().len()
}

/// Who says a line: "tool> " for a build, and nothing for Nix itself.
fn builder(line: &str) -> &str {
    let name = spaces(line);
    line.find("> ")
        .filter(|end| *end >= name && !line[name..*end].contains(' '))
        .map_or("", |end| &line[..end + 2])
}

/// Where the text of a line stands, without who says it and without the number that Nix writes before it.
fn content(line: &str) -> Range<usize> {
    let end = line.trim_end().len();
    let start = builder(line).len().min(end);
    let start = start + spaces(&line[start..end]);
    let number = length(&line[start..end], |letter| letter.is_ascii_digit());
    match line[start + number..end].strip_prefix('|') {
        Some(text) if number > 0 => end - text.trim_start().len()..end,
        _ => start..end,
    }
}

/// Where these words stand in a text, from the first to the last.
fn places(low: &str, words: impl IntoIterator<Item = &'static &'static str>) -> Vec<(usize, &'static str)> {
    // Most lines have none of them, and it takes less time to find that out than where they are.
    let words = words.into_iter().filter(|word| low.contains(**word));
    let mut places: Vec<_> =
        words.flat_map(|word| low.match_indices(*word).map(|(at, _)| (at, *word))).collect();
    places.sort_unstable();
    places
}

/// The same for names, which can go on before and after the word: `users.demo.hashedPasswordFile`.
fn names(
    low: &str,
    words: impl IntoIterator<Item = &'static &'static str>,
) -> Vec<(&'static str, Range<usize>)> {
    let mut names: Vec<(&str, Range<usize>)> = Vec::new();
    for (at, word) in places(low, words) {
        if names.last().is_none_or(|(_, last)| at >= last.end) {
            let end = at + word.len();
            let start = low[..at].trim_end_matches(is_of_name).len();
            names.push((word, start..end + length(&low[end..], is_of_name)));
        }
    }
    names
}

/// The names of secrets that have a sign behind them, each with the place behind it: `= value` or `: "value"`.
fn signs(low: &str) -> Vec<(&'static str, usize)> {
    let names = names(low, LINES.iter().chain(&KEYS)).into_iter();
    names.filter_map(|(word, name)| Some((word, name.end + sign(&low[name.end..])?))).collect()
}

/// Where the value begins in what follows a name, if there is a sign for one.
fn sign(rest: &str) -> Option<usize> {
    let sign = rest.trim_start_matches(['"', '\'', '\\', ' ']);
    let value = sign.strip_prefix(['=', ':'])?;
    // A comparison, or a path in the code of a program.
    (!value.starts_with(['=', ':'])).then(|| rest.len() - value.len())
}

fn private_key(low: &str) -> Vec<Range<usize>> {
    let start = low.find(KEY.0).filter(|start| low[*start..].contains("private key"));
    start.map(|start| start..low.trim_end().len()).into_iter().collect()
}

fn whole_line(low: &str) -> Vec<Range<usize>> {
    let end = low.trim_end().len();
    let start = places(low, &LINES).into_iter().find_map(|(at, name)| {
        let start = at + name.len();
        // The word alone is harmless, except for the first one, which can also be an argument.
        (sign(&low[start..end]).is_some() || (name == LINES[0] && start < end)).then_some(start)
    });
    start.map(|start| start..end).into_iter().collect()
}

/// Everything that begins like a token, and how many letters it is too short.
fn token_starts(low: &str) -> Vec<(Range<usize>, usize)> {
    let (mut found, mut end) = (Vec::new(), 0);
    let mut is_inside = false;
    for (at, letter) in low.bytes().enumerate() {
        if !is_inside && at >= end {
            let starts = |(start, _): &&(&str, usize)| {
                start.as_bytes()[0] == letter && low.as_bytes()[at..].starts_with(start.as_bytes())
            };
            if let Some((start, least)) = TOKENS.iter().find(starts) {
                let length = length(&low[at + start.len()..], is_of_token);
                let missing = least.saturating_sub(length);
                found.push((at..at + start.len() + length, missing));
                end = if missing == 0 { at + start.len() + length } else { end };
            }
        }
        is_inside = letter.is_ascii_alphanumeric();
    }
    found
}

fn tokens(low: &str) -> Vec<Range<usize>> {
    let whole = |(range, missing): (Range<usize>, usize)| (missing == 0).then_some(range);
    token_starts(low).into_iter().filter_map(whole).collect()
}

/// Keys that only have a form: those that sign packages, as in `example.org-1:…==`, and those of bots.
fn shapes(low: &str) -> Vec<Range<usize>> {
    let find = |(at, _): (usize, &str)| {
        let key = &low[at + 1..];
        let key = &key[..length(key, |letter| is_of_name(letter) || "+/=".contains(letter))];
        let is_number = |letter: char| letter.is_ascii_digit();
        let number = at - low[..at].trim_end_matches(is_number).len();
        let signs_packages = key.len() == 88 && key.ends_with("==") && !low[..at].ends_with("sha512");
        let is_of_bot = number >= 8 && key.len() >= 30 && key.starts_with("aa");
        (signs_packages || is_of_bot).then(|| at + 1..at + 1 + key.len())
    };
    low.match_indices(':').filter_map(find).collect()
}

/// The name and the password in `https://name:password@example.org`, and the password for `curl -u`.
fn logins(low: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    // An address can stand in another one, where some letters have a number.
    for (scheme, edge, sign) in [("://", "/", "@"), ("%3a%2f%2f", "%2f", "%40")] {
        let mut rest = low;
        while let Some((_, after)) = rest.split_once(scheme) {
            let word = &after[..length(after, |letter| !is_edge(letter))];
            let word = word.split(scheme).next().unwrap_or(word);
            let host = word.split(['?', '#']).next().and_then(|host| host.split(edge).next()).unwrap_or(word);
            let end = host.rfind(sign).or_else(|| {
                // A password can have such an edge in it, but a port cannot.
                let (_, port) = host.split_once(':')?;
                let is_port = port.bytes().all(|letter| letter.is_ascii_digit());
                word.rfind(sign).filter(|_| !is_port)
            });
            let start = low.len() - after.len();
            // This one is the same for everybody.
            found.extend(end.filter(|end| &word[..*end] != "git").map(|end| start..start + end));
            rest = after;
        }
    }
    if low.contains("curl") {
        for (at, name) in places(low, &["-u", "-user"]) {
            let rest = &low[at + name.len()..];
            let word = rest.trim_start_matches([' ', '=', '"', '\'']);
            let word = &word[..length(word, |letter| !letter.is_whitespace() && !"\"'".contains(letter))];
            let start = low.len() - rest.len() + rest.find(word).unwrap_or_default();
            if let Some((user, _)) = word.split_once(':').filter(|_| rest.starts_with([' ', '='])) {
                found.push(start + user.len() + 1..start + word.len());
            }
        }
    }
    found
}

/// The value in `?sig=value` or `&key=value`.
fn parameters(low: &str) -> Vec<Range<usize>> {
    let mut found: Vec<Range<usize>> = Vec::new();
    for (at, _) in low.match_indices(['?', '&']) {
        let name = &low[at + 1..];
        let name = &name[..length(name, is_of_name)];
        let start = at + 1 + name.len();
        let is_new = found.last().is_none_or(|last| at >= last.end);
        if is_new && low[start..].starts_with('=') && PARAMETERS.iter().any(|end| name.ends_with(end)) {
            let length = length(&low[start + 1..], |letter| !is_edge(letter) && letter != '&');
            found.push(start + 1..start + 1 + length);
        }
    }
    found.retain(|value| !value.is_empty());
    found
}

/// The values of everything that has the name of a secret.
fn values(low: &str) -> Vec<Range<usize>> {
    let mut found: Vec<_> = signs(low).into_iter().filter_map(|(_, start)| value(low, start)).collect();
    for (_, name) in names(low, &KEYS) {
        // An option of a command needs no sign.
        if low[name.clone()].starts_with("--") && low[name.end..].starts_with(' ') {
            found.extend(value(low, name.end));
        }
    }
    for (at, word) in places(low, &SHORT) {
        let end = at + word.len();
        let is_inside = low[..at].ends_with(|letter: char| letter.is_ascii_alphanumeric());
        let start = sign(&low[end..]).map(|start| end + start);
        let start = start.filter(|start| !is_inside && low[*start..].trim_start().starts_with('"'));
        found.extend(start.and_then(|start| value(low, start)));
    }
    found
}

/// The value that begins here.
fn value(low: &str, from: usize) -> Option<Range<usize>> {
    let is_nix = low[..from].ends_with(" =") && low[from..].starts_with(' ');
    let text = low[from..].trim_start_matches(['\\', ' ']);
    let text = if is_nix { text.trim_start_matches(['(', ' ']) } else { text };
    let start = low.len() - text.len();
    let line = start + text.trim_end().len();
    // Without an end, it is everything.
    let quoted = |quotes: usize| inside(low, start).unwrap_or(start + quotes..line);
    let is_any = |range: &Range<usize>| low[range.clone()].contains(is_of_name);
    let range = match text.chars().next()? {
        '\'' if text.starts_with("''") => Some(quoted(2)).filter(is_any)?,
        '"' | '\'' => quoted(1),
        '[' => Some(start..outside(text, ']').map_or(line, |end| start + end + 1)).filter(is_any)?,
        _ => {
            let word = start + length(text, |letter| !is_edge(letter) && letter != '&');
            // In the language of Nix, a function can stand before the value: `= lib.mkForce "value";`
            let end = outside(text, ';').filter(|_| is_nix).map(|end| start + end);
            let is_call = is_nix && low[word..line.max(word)].contains(['"', '\'']);
            start..end.or(is_call.then_some(line)).unwrap_or(word)
        }
    };
    let is_secret = !range.is_empty() && !HARMLESS.contains(&&low[range.clone()]);
    is_secret.then_some(range)
}

/// What stands between the quotes of which the first one is here.
fn inside(text: &str, at: usize) -> Option<Range<usize>> {
    if text[at..].starts_with("''") {
        // In the language of Nix, some letters after such quotes say that this is not the end.
        let from = at + 2;
        let mut ends = text[from..].match_indices("''").map(|(end, _)| from + end);
        return ends.find(|end| !text[end + 2..].starts_with(['\'', '$', '\\'])).map(|end| from..end);
    }
    // A quote that is part of the text has a "\" before it. If all of this stands between quotes itself, the first and
    // the last one have that as well, and those in between have more.
    let signs = |at: usize| at - text[..at].trim_end_matches('\\').len();
    let own = signs(at);
    let is_end = |end: &usize| signs(*end).checked_sub(own).is_none_or(|more| more % (2 * (own + 1)) == 0);
    let quote = text[at..].chars().next()?;
    let end = text[at + 1..].match_indices(quote).map(|(end, _)| at + 1 + end).find(is_end)?;
    Some(at + 1..end - signs(end).min(own))
}

/// Where a letter stands that is not between quotes. It stands nowhere if some of them have no end.
fn outside(text: &str, letter: char) -> Option<usize> {
    let mut from = 0;
    loop {
        let at = from + text[from..].find(['"', '\'', letter])?;
        if text[at..].starts_with(letter) {
            return Some(at);
        }
        from = inside(text, at)?.end;
        from += length(&text[from..], |letter| letter == '\\');
        from += if text[at..].starts_with("''") { 2 } else { 1 };
    }
}

/// What only words lead to: "token abc123def", "the password is …", "Bearer …" and `login name password …`.
fn words(low: &str) -> Vec<Range<usize>> {
    let text = &low[content(low)];
    let is_login = text.starts_with("login ") || (text.starts_with("machine ") && text.contains(" login "));
    let find = |(word, name): (&str, Range<usize>)| {
        let rest = low[name.end..].strip_prefix(' ')?;
        let rest = rest.strip_prefix("is ").unwrap_or(rest).trim_start_matches(['"', '\'', '`', ' ']);
        let length = length(rest, |letter| !is_edge(letter));
        let value = &rest[..length];
        let is_random = value.len() >= 8 && is_mixed(value) && value.chars().all(is_of_name);
        let is_long = word == "bearer" && value.len() >= 20;
        let is_whole = low[name].ends_with(word);
        let start = low.len() - rest.len();
        (is_whole && length > 0 && (is_random || is_long || is_login)).then(|| start..start + length)
    };
    names(low, KEYS.iter().chain(&["bearer"])).into_iter().filter_map(find).collect()
}

/// Takes the address out of a word that ends at the first letter that cannot be part of one, and writes down its server.
fn without_address(word: &str, hosts: &mut Vec<String>) -> String {
    let end = word.trim_end_matches(is_edge).len();
    let low = word[..end].to_ascii_lowercase();
    let Some(start) = address(&low) else { return word.into() };
    hosts.extend(server(&low));
    format!("{}[address]{}", &word[..start], &word[end..])
}

/// The server of an address, if it cannot be the name of something else.
fn server(low: &str) -> Option<String> {
    let host = known::host(low).trim_end_matches('.');
    let is_server = low.contains("://")
        || low.split_once('@').is_some_and(|(name, rest)| {
            let is_login = rest.strip_prefix(host).is_some_and(|after| after.starts_with(':'));
            !name.contains('/') && (is_login || host.contains('.'))
        });
    let is_name = host.chars().all(|letter| is_of_name(letter) || letter == '.');
    (is_server && is_name).then(|| host.to_string())
}

/// Whether everybody has this address. The name of another server can begin like one of those, and an address can have
/// another one in it.
fn is_public(address: &str) -> bool {
    let after = PUBLIC.iter().find_map(|known| address.strip_prefix(known).map(|after| (known, after)));
    after.is_some_and(|(known, after)| {
        let is_whole = known.ends_with('/')
            || after.trim_start_matches('.').is_empty()
            || after.starts_with(['/', ':', '?', '#']);
        is_whole && !after.contains("://")
    })
}

/// Where the part of an address begins that not everybody may know.
fn address(low: &str) -> Option<usize> {
    let starts = SCHEMES.iter().filter_map(|scheme| Some((low.find(scheme)?, scheme.len())));
    if let Some((at, length)) = starts.min() {
        let start = at + length;
        return (start < low.len() && !low[..start].ends_with("file://") && !is_public(&low[at..]))
            .then_some(start);
    }
    // `git@example.org:folder`, or somebody's mail. Services are named in the same way, as in `user@1000.service`.
    let (name, host) = low.split_once('@')?;
    let is_service = [".service", ".socket", ".slice", ".timer"].iter().any(|kind| host.ends_with(kind));
    let is_name = host.starts_with(|letter: char| letter.is_ascii_alphabetic()) && host.contains(['.', ':']);
    let is_host = is_name || known::host(low).parse::<Ipv4Addr>().is_ok();
    // `node_modules/@scope/name` is only a folder.
    let is_folder = name.is_empty() || name.ends_with('/');
    (is_host && !is_folder && !is_service).then_some(0)
}

/// Computers that a text names without an address, as in "connect to host desk port 22".
fn hosts(text: &str) -> Vec<String> {
    let low = text.to_ascii_lowercase();
    let find = |(at, word): (usize, &str)| {
        let rest = &low[at + word.len()..];
        let name = rest.strip_prefix(['\'', '"', '`']).unwrap_or(rest);
        let (name, after) = name.split_at(length(name, |letter| is_of_name(letter) || letter == '.'));
        // These words can also lead to anything else.
        let is_quoted = name.len() + after.len() < rest.len() && !after.starts_with(' ');
        let is_computer =
            word.contains("host") || is_quoted || name.contains('.') || after.starts_with(" port ");
        let next = after.trim_start_matches(':').chars().next();
        let is_whole = next.is_none_or(|letter| is_edge(letter) || letter.is_ascii_digit());
        (is_computer && is_whole).then(|| name.trim_end_matches('.').to_string())
    };
    places(&low, &HOSTS).into_iter().filter_map(find).collect()
}

/// Addresses that are made of numbers. A version can look like one, but mostly has a name before it.
fn numbers(low: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for is_v6 in [false, true] {
        let is_part = |letter: char| {
            letter.is_ascii_digit()
                || letter == '.'
                || (is_v6 && (letter == ':' || letter.is_ascii_hexdigit()))
        };
        let mut at = 0;
        while let Some(start) = low[at..].find(is_part).map(|start| at + start) {
            at = start + length(&low[start..], is_part);
            let text = low[start..at].trim_end_matches(['.', ':']);
            let is_private = if is_v6 {
                // Those of other computers begin like this. Otherwise it is code, or a time.
                let is_far = text.starts_with(['2', '3', 'f']) && text.find(':') == Some(4);
                is_far && text.parse::<Ipv6Addr>().is_ok()
            } else {
                let address = text.parse::<Ipv4Addr>();
                address.is_ok_and(|one| !one.is_loopback() && !one.is_unspecified() && one.octets()[0] < 255)
            };
            let is_inside = low[..start].ends_with(is_of_name) || low[at..].starts_with(is_of_name);
            if is_private && !is_inside {
                let zone = low[at..].strip_prefix('%').map_or(0, |zone| 1 + length(zone, is_of_name));
                let end = if zone > 0 { at + zone } else { start + text.len() };
                found.push(start..end);
            }
        }
    }
    found
}

/// The names that follow a word wherever it stands behind something fitting.
fn named_after(text: &str, word: &str, fits: impl Fn(Option<char>) -> bool) -> Vec<String> {
    let names = text.match_indices(word).filter(|(at, _)| fits(text[..*at].chars().next_back()));
    let mut names: Vec<String> = names
        .map(|(at, _)| {
            let rest = text[at + word.len()..].trim_start_matches(['\\', '"']);
            rest[..length(rest, is_of_name)].to_string()
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// "my-desk-27" → "my-desk", because a dot ends the name in the middle of a version.
fn without_version(name: &str) -> &str {
    let is_number = |end: &str| end.starts_with(|letter: char| letter.is_ascii_digit());
    name.rsplit_once('-').filter(|(_, end)| is_number(end)).map_or(name, |(start, _)| start)
}

fn without_names(text: String, mut names: Vec<String>, with: &str) -> String {
    let has_letters = |name: &str| name.contains(char::is_alphabetic);
    names.retain(|name| {
        name.len() > 1 && has_letters(name) && !COMMON.contains(&name.to_ascii_lowercase().as_str())
    });
    // The whole name goes before its parts.
    names.sort_by(|one, other| other.len().cmp(&one.len()).then_with(|| one.cmp(other)));
    names.dedup();
    names.iter().fold(text, |text, name| without_name(&text, name, with))
}

/// Replaces a name in large and small letters, but not in the middle of another word.
fn without_name(text: &str, name: &str, with: &str) -> String {
    let (low, name) = (text.to_ascii_lowercase(), name.to_ascii_lowercase());
    let starts_word = name.starts_with(char::is_alphanumeric);
    let ranges = low.match_indices(&name).map(|(at, _)| at..at + name.len()).filter(|range| {
        let is_inside = starts_word && low[..range.start].ends_with(char::is_alphanumeric);
        !is_inside && !low[range.end..].starts_with(char::is_alphanumeric)
    });
    replace(text, with, &ranges.collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person() -> Person {
        Person {
            home: "/home/demo".into(),
            names: vec!["demo".into(), "Dora Demo".into()],
            computers: vec!["desk".into()],
        }
    }

    fn check(lines: &[(&str, &str)], redact: impl Fn(&str) -> String) {
        for (before, after) in lines {
            assert_eq!(redact(before), *after);
        }
    }

    #[test]
    fn names_can_stay_but_no_token() {
        let text = "/home/demo has ghp_abcDEF0123456789";
        assert_eq!(for_others(text, None), "/home/demo has [removed]");
        assert_eq!(for_others(text, Some(&person())), "~ has [removed]");
    }

    #[test]
    fn tokens_go() {
        let lines = [
            ("got ghp_abcDEF0123456789 from it", "got [removed] from it"),
            ("ghp_", "ghp_"),
            ("x=github_pat_11AB_cd,glpat-aB-1c", "x=[removed],[removed]"),
            ("access-tokens = github.com=abc gitlab.com=PAT:def\nnext", "access-tokens[removed]\nnext"),
            (
                "nix build --option access-tokens 'github.com=abc'",
                "nix build --option access-tokens[removed]",
            ),
            ("> Authorization: Basic ZGVtbzpkZW1v", "> Authorization[removed]"),
            ("curl -H \"authorization\": \"token abc def\"", "curl -H \"authorization[removed]"),
            ("Cookie: a=b; c=d", "Cookie[removed]"),
            ("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln is over", "[removed] is over"),
            ("hash $6$salt$Zm9v/bar.baz", "hash [removed]"),
            ("dora:$y$j9T$abc:1:: $2y$05$abc", "dora:[removed]:1:: [removed]"),
            ("glptt-abc glsoat-abc glffct-abc GR1348941abc", "[removed] [removed] [removed] [removed]"),
            ("-H 'Bearer abc123def' or Bearer token", "-H 'Bearer [removed]' or Bearer token"),
            ("post https://hooks.slack.com/services/T0/B0/x now", "post https://[removed] now"),
            ("bot 123456789:AAabcdefghijklmnopqrstuvwxyzabcdefg", "bot 123456789:[removed]"),
            // Two that were too long for their line.
            ("a ghp_\nabcdef\nghi", "a ghp_\n[removed]\nghi"),
            ("eyJhbGciOiJIUzI1NiJ9.eyJz\nhbGci1\nbuilding\n", "[removed]\n[removed]\nbuilding\n"),
            ("ghp_abc\nbuilding\n", "[removed]\nbuilding\n"),
        ];
        check(&lines, secrets);
        let (public, secret) = ("Ab1/".repeat(11), "Ab1/".repeat(21) + "Ab==");
        assert_eq!(secrets(&format!("example.org-1:{public}")), format!("example.org-1:{public}"));
        assert_eq!(secrets(&format!("example.org-1:{secret} x")), "example.org-1:[removed] x");
    }

    #[test]
    fn values_of_secret_names_go() {
        let lines = [
            ("password = \"two words\";", "password = \"[removed]\";"),
            ("users.demo.hashedPassword = \"x\"; a = 1", "users.demo.hashedPassword = \"[removed]\"; a = 1"),
            ("API_KEY=abc run", "API_KEY=[removed] run"),
            (r#"{\"token\":\"abc\",\"id\":1}"#, r#"{\"token\":\"[removed]\",\"id\":1}"#),
            (
                "https://example.org/x?private_token=abc&id=1",
                "https://example.org/x?private_token=[removed]&id=1",
            ),
            ("tool --github-token abc --fast", "tool --github-token [removed] --fast"),
            ("clientSecret: a, passwd: b", "clientSecret: [removed], passwd: [removed]"),
            ("password = lib.mkForce \"a b\"; x = 1", "password = [removed]; x = 1"),
            ("password = (f ''a b'');", "password = ([removed];"),
            ("\"password\": [\"a\", \"b\"], x", "\"password\": [removed], x"),
            (
                "pass = \"a b\"; pin = \"1\"; bypass = \"c\"",
                "pass = \"[removed]\"; pin = \"[removed]\"; bypass = \"c\"",
            ),
            ("the password is hunter2hunter, not x", "the password is [removed], not x"),
            ("machine a.org login dora password abc", "machine a.org login dora password [removed]"),
            ("password = false; tokens: none", "password = false; tokens: none"),
            // A letter that needs more than one byte before the name.
            ("In function ‘get_token’: ‘token = a’", "In function ‘get_token’: ‘token = [removed]"),
        ];
        check(&lines, secrets);
    }

    #[test]
    fn values_in_other_lines_go() {
        let lines = [
            ("password=\nabc\nabc", "password=\n[removed]\nabc"),
            ("a> password:\nb> abc\na> \"a b\"\n", "a> password:\nb> abc\na> [removed]\n"),
            ("secrets:\n  db: 1\npassword:\ntwo words", "secrets:\n  db: 1\npassword:\ntwo words"),
            ("tokens:\n  - abc\n  - def\nabc", "tokens:\n  - [removed]\n  - [removed]\nabc"),
            ("access-tokens =\ngithub.com=a b\nc", "access-tokens[removed]\n[removed]\nc"),
            ("access-tokens = [\n  \"github.com=a\"\n];\nx", "access-tokens[removed]\n  [removed]\n];\nx"),
            ("password = ''\n  a b\n'';\n", "password = ''\n  [removed]\n'';\n"),
            ("token = ''\nnext line", "token = ''\nnext line"),
            (
                "machine a.org\n  login dora\n  password a b\npassword required",
                "machine a.org\n  login dora\n  password [removed]\npassword required",
            ),
        ];
        check(&lines, secrets);
    }

    /// What Nix 2.34 says about a mistake next to a secret.
    #[test]
    fn errors_of_nix_have_no_secrets() {
        let lines = [
            (
                "       at /etc/nixos/wg.nix:4:26:
            3|     privateKey = \"aBcD1234EfGh5678IjKl9012MnOp3456QrSt7890UvW=\";
            4|     listenPort = 51820 + \"x\";
             |                          ^
            5|     psk = \"correct horse battery\";",
                "       at /etc/nixos/wg.nix:4:26:
            3|     privateKey = \"[removed]\";
            4|     listenPort = 51820 + \"x\";
             |                          ^
            5|     psk = \"[removed]\";",
            ),
            (
                "            3|     -----BEGIN OPENSSH PRIVATE KEY-----
            4|     ${5}
             |     ^
            5|     b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ

       error: cannot coerce an integer to a string: 5",
                "            3|     [removed]
            4|     ${5}
             |     ^
            5|     [removed]

       error: cannot coerce an integer to a string: 5",
            ),
            (
                "       error: The option `users.users.dora.password' has conflicting definition values:
       - In `/nix/store/x-source/flake.nix':
           ''
             correct
             horse''
       - In `/nix/store/x-source/flake.nix': \"battery staple\"
       Use `lib.mkForce value` or `lib.mkDefault value` to change the priority on any of these definitions.
       error: A definition for option `networking.hostName' is not of type `string'. Definition values:
       - In `/nix/store/x-source/flake.nix': 5",
                "       error: The option `users.users.dora.password' has conflicting definition values:
       - In `/nix/store/x-source/flake.nix':
           [removed]
             [removed]
             [removed]
       - In `/nix/store/x-source/flake.nix': [removed]
       Use `lib.mkForce value` or `lib.mkDefault value` to change the priority on any of these definitions.
       error: A definition for option `networking.hostName' is not of type `string'. Definition values:
       - In `/nix/store/x-source/flake.nix': 5",
            ),
        ];
        check(&lines, secrets);
    }

    #[test]
    fn a_long_line_takes_no_time() {
        let start = std::time::Instant::now();
        assert!(secrets(&"a=token(b);".repeat(20_000)).starts_with("a=token(b);"));
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn quotes_inside_of_a_value_are_not_its_end() {
        let lines = [
            (r#"password = "alpha\"omega"; x = 1;"#, r#"password = "[removed]"; x = 1;"#),
            (r#"password = "alpha\\"; x = "1";"#, r#"password = "[removed]"; x = "1";"#),
            (r#"{"password":"alpha\"omega","x":"1"}"#, r#"{"password":"[removed]","x":"1"}"#),
            (r#"{\"password\":\"alpha\",\"x\":\"1\"}"#, r#"{\"password\":\"[removed]\",\"x\":\"1\"}"#),
            (r#"{\"password\":\"alpha\\\"omega\",\"x\":1}"#, r#"{\"password\":\"[removed]\",\"x\":1}"#),
            (r#"password = "alpha\"omega"#, r#"password = "[removed]"#),
            (r"password='alpha\'omega' x", r"password='[removed]' x"),
            ("password = ''alpha'''omega''; x = 1;", "password = ''[removed]''; x = 1;"),
            (r#"password = lib.mkForce "alpha;omega"; x = 1;"#, "password = [removed]; x = 1;"),
            (r#"password = lib.mkForce ''alpha;omega''; x = 1;"#, "password = [removed]; x = 1;"),
            (r#"tokens = [ "alpha]omega" "b" ]; x = [ 1 ];"#, "tokens = [removed]; x = [ 1 ];"),
        ];
        check(&lines, secrets);
    }

    #[test]
    fn only_the_whole_name_of_a_server_is_public() {
        let person = Person::default();
        let lines = [
            ("get https://cache.nixos.org/nar/x", "get https://cache.nixos.org/nar/x"),
            ("from https://cache.nixos.org.", "from https://cache.nixos.org."),
            ("get https://cache.nixos.org.example.test/team", "get https://[address]"),
            ("get https://cache.nixos.org-example.test/team", "get https://[address]"),
            ("get https://example.test/?from=https://nixos.org/", "get https://[address]"),
            ("get https://nixos.org/?from=https://example.test/", "get https://[address]"),
            ("Logged in as demo-77\n- done, demo-77", "Logged in as [user]\n- done, [user]"),
        ];
        check(&lines, |text| private(text, &person));
    }

    #[test]
    fn logins_go() {
        let lines = [
            (
                "fetching 'https://demo:abc@example.org/x.git'",
                "fetching 'https://[removed]@example.org/x.git'",
            ),
            (
                "https://abc@example.org and http://d:e@f",
                "https://[removed]@example.org and http://[removed]@f",
            ),
            ("ssh://git@example.org/x", "ssh://git@example.org/x"),
            ("https://demo:a/b#c@example.org/x", "https://[removed]@example.org/x"),
            ("http://localhost:80/@vite/x", "http://localhost:80/@vite/x"),
            (
                "url=https%3A%2F%2Fdemo%3Aabc%40example.org%2Fx",
                "url=https%3A%2F%2F[removed]%40example.org%2Fx",
            ),
            ("curl -u demo:abc --url http://a.org", "curl -u demo:[removed] --url http://a.org"),
            ("curl --user 'demo:abc' -x", "curl --user 'demo:[removed]' -x"),
            ("chown -u 1:2", "chown -u 1:2"),
            ("https://example.org/@scope/a", "https://example.org/@scope/a"),
        ];
        check(&lines, secrets);
    }

    #[test]
    fn signed_addresses_and_private_keys_go() {
        let lines = [
            (
                "get https://example.org/a?key=abc&id=1&X-Sig=d/e%3D, then",
                "get https://example.org/a?key=[removed]&id=1&X-Sig=[removed], then",
            ),
            ("a ? key && b ?key", "a ? key && b ?key"),
            (
                "it has\nx> -----BEGIN OPENSSH PRIVATE KEY-----\nx> b3BlbnNzaC1r\ny> two words\nx> AAA=\nx> -----END OPENSSH PRIVATE KEY-----\nx> done\n",
                "it has\nx> [removed]\nx> [removed]\ny> two words\nx> [removed]\nx> -----END OPENSSH PRIVATE KEY-----\nx> done\n",
            ),
            (r"k = '-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----'", "k = '[removed]"),
            ("-----BEGIN CERTIFICATE-----\nabc", "-----BEGIN CERTIFICATE-----\nabc"),
        ];
        check(&lines, secrets);
        let mut parts = Secrets::default();
        assert_eq!(parts.take_out("-----BEGIN RSA PRIVATE KEY-----"), "[removed]");
        assert_eq!(parts.take_out("abc"), "[removed]");
        assert_eq!(parts.take_out("-----END RSA PRIVATE KEY-----"), "-----END RSA PRIVATE KEY-----");
        assert_eq!(parts.take_out("abc"), "abc");
    }

    #[test]
    fn suspects_come_with_what_stands_before_them() {
        let line = "token_color = \"red\"; password = \"two words\"";
        assert_eq!(
            suspects(line),
            [("token_color = \"", "red"), ("token_color = \"red\"; password = \"", "two words")]
        );
        assert_eq!(suspects("# -----BEGIN PRIVATE KEY-----"), [("# ", "-----BEGIN PRIVATE KEY-----")]);
        assert!(suspects("größer = 日本語").is_empty());
    }

    #[test]
    fn ordinary_lines_stay() {
        for line in [
            "syntax error near unexpected token `('",
            "Waiting for the password",
            "if token == other { Token::new() }",
            "building '/nix/store/4q77zqfavri7qgnhcsla2lhjbplxqjdv-task-token-1.0.drv'",
            "narHash=sha256-f4sd/EZrYknwbL5VyRdN8leOd1TaeT/e0kTvXLoqOPE=",
            "/run/secrets/wifi is missing",
            "npm_config_build_from_source=true",
            "test authorization::tests::test_token ... ok",
            "sha512:4vP8mGk1Zr0QeYx2T7uNc9Wd3Bf6Hj5Ls8Aa1Rk0Ew2Uy4Io6Pq8Zx1Cv3Bn5Ml7Kj9Hg0Fd2Sa4Qw6Er8==",
            "polkit: authorization failed, gorilla-cookie-2.1 is there",
            "größer – 日本語 – �",
            "",
        ] {
            assert_eq!(secrets(line), line);
        }
    }

    #[test]
    fn nobody_is_named() {
        let lines = [
            ("at /home/demo/nixos/hosts/desk/a.nix:1:2", "at ~/nixos/hosts/[computer]/a.nix:1:2"),
            ("/home/demo2/x and DEMO's demonstration", "/home/[user]/x and [user]'s demonstration"),
            ("by Dora Demo <dora@example.org>", "by [user] <[address]>"),
            ("nixos-system-desk-27.05.20261216", "nixos-system-[computer]-27.05.20261216"),
            (
                ".#nixosConfigurations.\"laptop\".config, nixos-system-laptop-27.05",
                ".#nixosConfigurations.\"[computer]\".config, nixos-system-[computer]-27.05",
            ),
            // The configuration can have another name than the computer.
            ("nixos-system-my-box-27.05.drv for my-box", "nixos-system-[computer]-27.05.drv for [computer]"),
            ("user@1000.service failed on nixos", "user@1000.service failed on nixos"),
            ("~/nixos/home/programs/git.nix, programs", "~/nixos/home/programs/git.nix, programs"),
        ];
        check(&lines, |text| private(text, &person()));
        let common = Person { computers: vec!["nixos".into()], names: vec!["x".into()], ..Person::default() };
        assert_eq!(private("nixos-system-nixos x", &common), "nixos-system-nixos x");
    }

    #[test]
    fn other_people_are_not_named() {
        let lines = [
            (
                "/nix/var/nix/profiles/per-user/bob is of bob",
                "/nix/var/nix/profiles/per-user/[user] is of [user]",
            ),
            ("home-manager-bob.service failed", "home-manager-[user].service failed"),
            ("unit-home-manager-bob.service.drv", "unit-home-manager-[user].service.drv"),
            (
                "Failed to start Home Manager environment for bob.",
                "Failed to start Home Manager environment for [user].",
            ),
            (
                "home-manager.users.bob.home, home-manager-path.drv",
                "home-manager.users.[user].home, home-manager-path.drv",
            ),
            ("/home/git/x says: git was not found", "/home/git/x says: git was not found"),
        ];
        check(&lines, |text| private(text, &person()));
        let accounts = "root:x:0:0:System administrator::\nnginx:x:60:60::/:\nbob:x:1001:100:Bob Builder,1:/:\n\
                        nixbld1:x:30001:30000:Nix build user 1:/:\nnobody:x:65534:65534:x:/:\nbroken\n";
        assert_eq!(people(accounts).collect::<Vec<_>>(), ["bob", "Bob Builder"]);
    }

    #[test]
    fn other_computers_are_not_named() {
        let lines = [
            (
                "'https://demo:abc@git.example.org/x': Could not resolve host: git.example.org",
                "'https://[address]': Could not resolve host: [address]",
            ),
            (
                "cannot build on 'ssh-ng://dora@nas': error: failed to start SSH connection to 'nas'",
                "cannot build on 'ssh-ng://[address]': error: failed to start SSH connection to '[address]'",
            ),
            (
                "ssh: connect to host nas port 22: Connection refused",
                "ssh: connect to host [address] port 22: Connection refused",
            ),
            (
                "Failed to connect to nas port 443, nas is off",
                "Failed to connect to [address] port 443, [address] is off",
            ),
            ("dora@192.168.178.20: Permission denied", "[address] Permission denied"),
            (
                "The authenticity of host 'nas (10.0.0.5)' is unknown",
                "The authenticity of host '[address] ([address])' is unknown",
            ),
            ("10.0.0.5:22 and fe80::1ff:fe23:4567:890a%eth0.", "[address]:22 and [address]."),
            ("[2a02:1234::1]:22, 10.1.2.3/24", "[[address]]:22, [address]/24"),
            // What everybody has, and what only looks like the name of a computer.
            (
                "'https://github.com/dora/x': Could not resolve host: github.com",
                "'https://[address]': Could not resolve host: github.com",
            ),
            (
                "127.0.0.1 ::1 0.0.0.0 tool-1.2.3.4 so.1.2.3.4 12:30:15 a::b 152.0.7444.59",
                "127.0.0.1 ::1 0.0.0.0 tool-1.2.3.4 so.1.2.3.4 12:30:15 a::b 152.0.7444.59",
            ),
            (
                "Failed to connect to the bus, the reason is connection to 'https://",
                "Failed to connect to the bus, the reason is connection to 'https://",
            ),
            ("node_modules/@scope/name.js, @scope/name", "node_modules/@scope/name.js, @scope/name"),
        ];
        check(&lines, |text| private(text, &person()));
    }

    #[test]
    fn private_addresses_go() {
        let lines = [
            ("input 'github:dora/secret-place/abc?dir=x'", "input 'github:[address]'"),
            ("'«git+ssh://git@example.org/dora/x.git?ref=a»/flake.nix'", "'«git+ssh://[address]»/flake.nix'"),
            ("fatal: git@example.org:dora/x.git is gone", "fatal: [address] is gone"),
            ("--url=https://example.org/x, then", "--url=https://[address], then"),
            ("Git tree 'git+file:///home/demo/f1'", "Git tree 'git+file://~/f1'"),
            (
                "'https://cache.nixos.org/a.narinfo' for github:NixOS/nixpkgs/1",
                "'https://cache.nixos.org/a.narinfo' for github:NixOS/nixpkgs/1",
            ),
        ];
        check(&lines, |text| private(text, &person()));
    }
}
