//! Takes out what must not be kept, and what nobody else should read. It rather takes out too much than too little.

use std::{env, fs, ops::Range};

use super::facts;

const GONE: &str = "[removed]";

/// How tokens and hashes of passwords begin, and how many letters follow at least. Here and below, everything is in
/// small letters.
const TOKENS: [(&str, usize); 25] = [
    ("ghp_", 1),
    ("gho_", 1),
    ("ghu_", 1),
    ("ghs_", 1),
    ("ghr_", 1),
    ("github_pat_", 1),
    ("glpat-", 1),
    ("gldt-", 1),
    ("glrt-", 1),
    ("gloas-", 1),
    ("glcbt-", 1),
    ("xoxb-", 1),
    ("xoxp-", 1),
    ("tskey-", 1),
    ("age-secret-key-", 1),
    ("$argon2", 1),
    ("$2b$", 1),
    ("$6$", 1),
    ("$y$", 1),
    // These are words of their own as well, so only something long counts.
    ("akia", 16),
    ("eyj", 20),
    ("hf_", 30),
    ("npm_", 36),
    ("pypi-", 40),
    ("sk-", 20),
];

/// Names that stand before something secret. Often they go on, as in `passwordFile` or `tokens`.
const KEYS: [&str; 11] = [
    "api-key",
    "api_key",
    "apikey",
    "credential",
    "passphrase",
    "passwd",
    "password",
    "private-key",
    "private_key",
    "secret",
    "token",
];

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

/// What stands before an address.
const SCHEMES: [&str; 4] = ["://", "github:", "gitlab:", "sourcehut:"];

/// Names that say nothing about anybody.
const COMMON: [&str; 5] = ["root", "user", "nix", "nixos", "localhost"];

/// A search for the next secret in a text in small letters, from a place on.
type Finder = fn(&str, usize) -> Option<Range<usize>>;

const FINDERS: [Finder; 5] = [next_line, next_token, next_login, next_parameter, next_value];

/// Everything in a line that could be a secret, each with what stands before it.
pub fn suspects(line: &str) -> Vec<(&str, &str)> {
    let low = line.to_ascii_lowercase();
    let mut found = Vec::new();
    for next in FINDERS {
        let mut at = 0;
        while let Some(range) = next(&low, at) {
            at = range.end;
            found.push((&line[..range.start], &line[range]));
        }
    }
    found.extend(key_start(&low).map(|start| line.split_at(start)));
    found
}

/// Takes out what opens a door: tokens, passwords, private keys, and what is needed to log in to an address.
pub fn secrets(text: &str) -> String {
    Secrets::default().take_out(text)
}

/// Does the same for a text that comes in parts, because a private key can begin in one and end in another.
#[derive(Default)]
pub struct Secrets {
    /// How many more lines can belong to a key.
    in_key: usize,
}

impl Secrets {
    pub fn take_out(&mut self, text: &str) -> String {
        text.split_inclusive('\n').map(|line| self.without(line)).collect()
    }

    fn without(&mut self, line: &str) -> String {
        let mut line = self.without_key(line);
        for next in FINDERS {
            line = replace(&line, GONE, next);
        }
        line
    }

    fn without_key(&mut self, line: &str) -> String {
        let low = line.to_ascii_lowercase();
        let end = low.trim_end().len();
        if let Some(start) = key_start(&low) {
            self.in_key = if low[start..].contains(KEY.1) { 0 } else { KEY_LINES };
            return format!("{}{GONE}{}", &line[..start], &line[end..]);
        }
        if self.in_key == 0 {
            return line.into();
        }
        self.in_key = if low.contains(KEY.1) { 0 } else { self.in_key - 1 };
        // Several builds talk at the same time, so not every line belongs to the key. Each begins with a name and "> ".
        let start = low[..end].rfind("> ").map_or(0, |at| at + 2);
        let is_of_key = |letter: char| letter.is_ascii_alphanumeric() || "+/=".contains(letter);
        if start < end && low[start..end].trim_start().chars().all(is_of_key) {
            return format!("{}{GONE}{}", &line[..start], &line[end..]);
        }
        line.into()
    }
}

/// Where a private key begins in a line in small letters.
fn key_start(low: &str) -> Option<usize> {
    low.find(KEY.0).filter(|start| low[*start..].contains("private key"))
}

/// Somebody and a computer whose traces are taken out.
#[derive(Clone, Debug, Default)]
pub struct Person {
    pub home: String,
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
            names: names.map(str::to_string).collect(),
            computers: vec![computer.trim().into()],
        }
    }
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
    let homes = named_after(&text, "/home/", |before| before.is_none_or(edge));
    let systems = named_after(&text, "nixos-system-", |_| true);
    let systems = systems.iter().map(|name| without_version(name).to_string());
    let computers = named_after(&text, "nixosConfigurations.", |_| true).into_iter().chain(systems).collect();
    text = text.split_inclusive(is_edge).map(without_address).collect();
    text = without_names(text, [&person.names[..], &homes].concat(), "[user]");
    without_names(text, [person.computers.clone(), computers].concat(), "[computer]")
}

/// Puts something else in the place of everything that `next` finds in the text in small letters, from a place on.
fn replace(text: &str, with: &str, next: impl Fn(&str, usize) -> Option<Range<usize>>) -> String {
    let low = text.to_ascii_lowercase();
    let (mut new, mut at) = (String::with_capacity(text.len()), 0);
    while let Some(range) = next(&low, at) {
        new.push_str(&text[at..range.start]);
        new.push_str(with);
        at = range.end;
    }
    new.push_str(&text[at..]);
    new
}

fn is_of_name(letter: char) -> bool {
    letter.is_ascii_alphanumeric() || letter == '-' || letter == '_'
}

fn is_edge(letter: char) -> bool {
    letter.is_whitespace() || "'\"`«»<>()[]{},;".contains(letter)
}

/// The length of the first part of a text, in which all letters are like this.
fn length(text: &str, is_like: impl Fn(char) -> bool) -> usize {
    text.find(|letter| !is_like(letter)).unwrap_or(text.len())
}

fn next_line(low: &str, from: usize) -> Option<Range<usize>> {
    let end = low.trim_end().len();
    let start = LINES.iter().filter_map(|name| {
        let start = from + low.get(from..end)?.find(name)? + name.len();
        let rest = low[start..end].trim_start_matches(['"', '\'', '\\', ' ']);
        // The word alone is harmless, except for the first one, which can also be an argument.
        (rest.starts_with([':', '=']) || (*name == LINES[0] && !rest.is_empty())).then_some(start)
    });
    start.min().map(|start| start..end)
}

fn next_token(low: &str, from: usize) -> Option<Range<usize>> {
    let ranges = TOKENS.iter().filter_map(|(start, least)| {
        low[from..].match_indices(start).find_map(|(at, _)| {
            let at = from + at;
            let rest = &low[at + start.len()..];
            let length = length(rest, |letter| is_of_name(letter) || "./+=$~".contains(letter));
            let is_inside = low[..at].ends_with(|letter: char| letter.is_ascii_alphanumeric());
            (length >= *least && !is_inside).then(|| at..at + start.len() + length)
        })
    });
    ranges.min_by_key(|range| range.start)
}

/// The name and the password in `https://name:password@example.org`.
fn next_login(low: &str, from: usize) -> Option<Range<usize>> {
    low[from..].match_indices("://").find_map(|(at, _)| {
        let start = from + at + "://".len();
        let host =
            &low[start..][..length(&low[start..], |letter| !is_edge(letter) && !"/?#".contains(letter))];
        // This one is the same for everybody.
        host.rfind('@').filter(|end| &host[..*end] != "git").map(|end| start..start + end)
    })
}

/// The value in `?sig=value` or `&key=value`.
fn next_parameter(low: &str, from: usize) -> Option<Range<usize>> {
    low[from..].match_indices(['?', '&']).find_map(|(at, _)| {
        let start = from + at + 1;
        let name = &low[start..][..length(&low[start..], is_of_name)];
        let start = start + name.len() + 1;
        let value = low[start - 1..].strip_prefix('=')?;
        let length = length(value, |letter| !is_edge(letter) && letter != '&');
        (length > 0 && PARAMETERS.iter().any(|end| name.ends_with(end))).then(|| start..start + length)
    })
}

fn next_value(low: &str, mut from: usize) -> Option<Range<usize>> {
    loop {
        let starts = KEYS.iter().filter_map(|key| low[from..].find(key));
        let start = from + starts.min()?;
        from = start + length(&low[start..], is_of_name);
        let name = low[..start].rfind(|letter| !is_of_name(letter)).map_or(0, |at| at + 1);
        if let Some(value) = value(&low[from..], low[name..].starts_with("--")) {
            return Some(from + value.start..from + value.end);
        }
    }
}

/// Finds the value in what follows a name: `= value`, `: "value"`, or only `value` for an option of a command.
fn value(rest: &str, is_option: bool) -> Option<Range<usize>> {
    let sign = rest.trim_start_matches(['"', '\'', '\\', ' ']);
    let value = match sign.strip_prefix(['=', ':']) {
        // A comparison, or a path in the code of a program.
        Some(value) if value.starts_with(['=', ':']) => return None,
        Some(value) => value.trim_start_matches(['\\', ' ']),
        None if is_option && rest.starts_with(' ') => sign,
        None => return None,
    };
    let quote = value.chars().next().filter(|letter| ['"', '\''].contains(letter));
    let value = &value[quote.map_or(0, char::len_utf8)..];
    let start = rest.len() - value.len();
    let length = match quote {
        Some(quote) => length(value, |letter| letter != quote && letter != '\n'),
        None => length(value, |letter| !is_edge(letter) && letter != '&'),
    };
    (length > 0).then(|| start..start + length)
}

/// Takes the address out of a word that ends at the first letter that cannot be part of one.
fn without_address(word: &str) -> String {
    let end = word.trim_end_matches(is_edge).len();
    match address(&word[..end].to_ascii_lowercase()) {
        Some(start) => format!("{}[address]{}", &word[..start], &word[end..]),
        None => word.into(),
    }
}

/// Where the part of an address begins that not everybody may know.
fn address(low: &str) -> Option<usize> {
    if PUBLIC.iter().any(|known| low.contains(known)) {
        return None;
    }
    let ends = SCHEMES.iter().filter_map(|scheme| Some(low.find(scheme)? + scheme.len()));
    if let Some(start) = ends.min() {
        return (start < low.len() && !low[..start].ends_with("file://")).then_some(start);
    }
    // `git@example.org:folder`, or somebody's mail. Services are named in the same way, as in `user@1000.service`.
    let (name, host) = low.split_once('@')?;
    let is_service = [".service", ".socket", ".slice", ".timer"].iter().any(|kind| host.ends_with(kind));
    let is_host = host.starts_with(|letter: char| letter.is_ascii_alphabetic()) && host.contains(['.', ':']);
    (!name.is_empty() && is_host && !is_service).then_some(0)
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
    names.retain(|name| name.len() > 1 && !COMMON.contains(&name.to_ascii_lowercase().as_str()));
    // The whole name goes before its parts.
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    names.iter().fold(text, |text, name| without_name(&text, name, with))
}

/// Replaces a name in large and small letters, but not in the middle of another word.
fn without_name(text: &str, name: &str, with: &str) -> String {
    let name = name.to_ascii_lowercase();
    let starts_word = name.starts_with(char::is_alphanumeric);
    replace(text, with, |low, from| {
        low[from..].match_indices(&name).find_map(|(at, _)| {
            let range = from + at..from + at + name.len();
            let is_inside = starts_word && low[..range.start].ends_with(char::is_alphanumeric);
            (!is_inside && !low[range.end..].starts_with(char::is_alphanumeric)).then_some(range)
        })
    })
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
        ];
        check(&lines, secrets);
    }

    #[test]
    fn values_of_secret_names_go() {
        let lines = [
            ("password = \"two words\";", "password = \"[removed]\";"),
            ("users.demo.hashedPassword = \"x\"; a = 1", "users.demo.hashedPassword = \"[removed]\"; a = 1"),
            ("API_KEY=abc run", "API_KEY=[removed] run"),
            (r#"{\"token\":\"abc\",\"id\":1}"#, r#"{\"token\":\"[removed]",\"id\":1}"#),
            (
                "https://example.org/x?private_token=abc&id=1",
                "https://example.org/x?private_token=[removed]&id=1",
            ),
            ("tool --github-token abc --fast", "tool --github-token [removed] --fast"),
            ("clientSecret: a, passwd: b", "clientSecret: [removed], passwd: [removed]"),
        ];
        check(&lines, secrets);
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
