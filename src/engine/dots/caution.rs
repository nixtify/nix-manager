//! Why a folder is better left out of the repository: caches only make it large, and logins are nobody else's business.

use std::{
    collections::VecDeque,
    fs,
    mem::discriminant,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use super::{MOST_BYTES, folders};
use crate::{engine::redact, util::Cancel};

/// The path is always the one inside of the folder.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Caution {
    /// This line of a file looks like it has a password or a token in it.
    Secret(PathBuf, usize),
    /// The name of a file says that a login is in it.
    Login(PathBuf),
    /// The program is known for keeping its logins in this folder.
    KeepsLogins,
    /// A repository inside of the folder. Git would only see that there is one, and send none of its files.
    OwnRepository(PathBuf),
    /// A link into the store, so the configuration of NixOS or Home Manager takes care of it already.
    FromNix(PathBuf),
    Cache(PathBuf),
    /// It changes all the time, and two versions can never be brought together.
    Database(PathBuf),
    /// Files of this size are not sent.
    TooLarge(PathBuf),
    /// There is more in here than anybody has looked at.
    Endless,
}

/// Folders of programs that keep logins, history or messages in them, in small letters. Often a word for the version
/// follows, as in "google-chrome-beta".
const PROGRAMS: [&str; 39] = [
    "1password",
    "bitwarden",
    "bravesoftware",
    "chromium",
    "discord",
    "discordcanary",
    "discordptb",
    "doctl",
    "element",
    "evolution",
    "filezilla",
    "gcloud",
    "geary",
    "gh",
    "github-copilot",
    "glab-cli",
    "google-chrome",
    "hub",
    "kdeconnect",
    "keybase",
    "legcord",
    "microsoft-edge",
    "mozilla",
    "obs-studio",
    "op",
    "opera",
    "rclone",
    "remmina",
    "rustdesk",
    "signal",
    "slack",
    "sops",
    "spotify",
    "syncthing",
    "teams-for-linux",
    "thunderbird",
    "vesktop",
    "vivaldi",
    "zoom",
];
/// Names this short are never followed by a version, but others begin like them.
const SHORT: usize = 4;

const LOGINS: [&str; 17] = [
    ".netrc",
    "access_tokens.db",
    "auth.json",
    "cookie",
    "cookies",
    "cookies.sqlite",
    "credentials",
    "credentials.db",
    "credentials.json",
    "credentials.toml",
    "key4.db",
    "keys.txt",
    "login data",
    "logins.json",
    "token",
    "token.json",
    "tokens.json",
];
const LOGIN_ENDINGS: [&str; 7] = [".kdbx", ".key", ".keystore", ".p12", ".pem", ".pfx", ".token"];
const LOGIN_STARTS: [&str; 5] = ["id_dsa", "id_ecdsa", "id_ed25519", "id_rsa", "secret"];

const CACHES: [&str; 19] = [
    ".cache",
    "__pycache__",
    "blob_storage",
    "cache",
    "cachestorage",
    "caches",
    "code cache",
    "crash reports",
    "crashpad",
    "dawncache",
    "gpucache",
    "indexeddb",
    "local storage",
    "logs",
    "node_modules",
    "service worker",
    "session storage",
    "shadercache",
    "tmp",
];
const DATABASES: [&str; 6] = [".db", ".ldb", ".sqlite", ".sqlite-wal", ".sqlite3", ".vscdb"];

/// How long the texts of a folder are read, and how large each of them may be. Nobody writes a longer one by hand.
const PATIENCE: Duration = Duration::from_millis(1500);
const TEXT: u64 = 256 << 10;

/// Names that stand right before something secret.
const KEYS: [&str; 13] = [
    "password",
    "passwd",
    "passphrase",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "private_key",
    "privatekey",
    "presharedkey",
    "psk",
    "credential",
];

impl Caution {
    /// Whether others would get something that opens a door.
    pub fn is_secret(&self) -> bool {
        matches!(self, Self::Secret(..) | Self::Login(_) | Self::KeepsLogins)
    }

    pub fn text(&self) -> String {
        let name = |path: &Path| path.display().to_string();
        match self {
            Self::Secret(file, line) => {
                format!("Line {line} of “{}” looks like a password or a token", name(file))
            }
            Self::Login(file) => format!("“{}” usually has a login in it", name(file)),
            Self::KeepsLogins => "This program keeps logins or private things in its folder".into(),
            Self::OwnRepository(folder) if folder.as_os_str().is_empty() => {
                "It is a Git repository of its own, so none of its files would be sent".into()
            }
            Self::OwnRepository(folder) => {
                format!(
                    "“{}” is a Git repository of its own, so none of its files would be sent",
                    name(folder)
                )
            }
            Self::FromNix(file) => format!("“{}” comes from your configuration already", name(file)),
            Self::Cache(folder) => format!("“{}” only keeps what can be found out again", name(folder)),
            Self::Database(file) => format!("“{}” is a database, which changes all the time", name(file)),
            Self::TooLarge(file) => {
                format!("“{}” is larger than {} MB and would stay here", name(file), MOST_BYTES >> 20)
            }
            Self::Endless => "There is more in it than settings".into(),
        }
    }

    /// What the name of the folder says.
    pub fn of_program(name: &str) -> Option<Self> {
        let name = name.to_lowercase();
        let is_it = |known: &&str| {
            let rest = name.strip_prefix(*known);
            rest.is_some_and(|rest| rest.is_empty() || (known.len() > SHORT && rest.starts_with(['-', ' '])))
        };
        PROGRAMS.iter().any(is_it).then_some(Self::KeepsLogins)
    }

    /// What the name of something in the folder says.
    pub fn of_entry(path: &Path, kind: fs::FileType, size: u64) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        let file = || path.to_path_buf();
        if name == ".git" {
            return Some(Self::OwnRepository(path.parent().unwrap_or(Path::new("")).into()));
        }
        if kind.is_dir() {
            return CACHES.contains(&&*name).then(|| Self::Cache(file()));
        }
        if LOGINS.contains(&&*name)
            || LOGIN_ENDINGS.iter().any(|end| name.ends_with(end))
            || LOGIN_STARTS.iter().any(|start| name.starts_with(start)) && !name.ends_with(".pub")
        {
            return Some(Self::Login(file()));
        }
        if DATABASES.iter().any(|end| name.ends_with(end)) {
            return Some(Self::Database(file()));
        }
        (size > MOST_BYTES).then(|| Self::TooLarge(file()))
    }

    /// Adds one, but only the first of its kind. One reason is enough.
    pub fn add_to(self, list: &mut Vec<Self>) {
        if list.iter().all(|known| discriminant(known) != discriminant(&self)) {
            list.push(self);
        }
    }
}

/// The first line of a text that looks like a password or a token.
fn secret_line(text: &str) -> Option<usize> {
    let is_secret =
        |line: &str| redact::suspects(line).into_iter().any(|(before, value)| is_real(before, value));
    text.lines().position(is_secret).map(|at| at + 1)
}

/// Whether the value behind a suspicious name is really something to hide. `token_color = "red"` is not.
fn is_real(before: &str, value: &str) -> bool {
    if value.to_ascii_lowercase().starts_with("-----begin") {
        return true;
    }
    let value = value.trim_start_matches([' ', ':', '=', '"', '\'']).trim_end_matches(['"', '\'', ';', ',']);
    // Something that only says where to find it, a color or an address.
    let points_elsewhere =
        value.starts_with(['$', '/', '~', '.', '%', '!', '{', '<', '#', '@']) || value.contains("://");
    let has = |is_like: fn(&u8) -> bool| value.bytes().any(|byte| is_like(&byte));
    let is_mixed = has(u8::is_ascii_digit) && has(u8::is_ascii_alphabetic);
    let is_letter = |letter: char| letter.is_ascii_alphanumeric() || letter == '-' || letter == '_';
    let before = before.trim_end_matches(|letter| !is_letter(letter)).to_ascii_lowercase();
    let is_named = KEYS.iter().any(|key| before.trim_end_matches('s').ends_with(key));
    let is_harmless = ["false", "default", "enabled", "disabled"].contains(&value)
        || value.bytes().all(|byte| byte.is_ascii_digit());
    !points_elsewhere && !is_harmless && ((is_named && value.len() >= 6) || (is_mixed && value.len() >= 12))
}

/// Looks into the texts of a folder as well. That takes up to a second or two.
pub fn look_closer(folder: &Path, list: &mut Vec<Caution>, cancel: &Cancel) {
    let start = Instant::now();
    let mut waiting = VecDeque::from([PathBuf::new()]);
    while let Some(place) = waiting.pop_front() {
        for (path, data) in folders::entries(folder, &place) {
            if cancel.is_cancelled() {
                return;
            }
            if start.elapsed() > PATIENCE {
                return Caution::Endless.add_to(list);
            }
            let is_plain =
                matches!(Caution::of_entry(&path, data.file_type(), 0), None | Some(Caution::Database(_)));
            if data.is_dir() && is_plain {
                waiting.push_back(path);
            } else if data.is_file() && is_plain && data.len() <= TEXT {
                let bytes = fs::read(folder.join(&path)).unwrap_or_default();
                let line = (!bytes.contains(&0)).then(|| secret_line(&String::from_utf8_lossy(&bytes)));
                if let Some(line) = line.flatten() {
                    return Caution::Secret(path, line).add_to(list);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_secrets_and_harmless_lines() {
        for line in [
            "password = \"correct horse\"",
            "\"apiKey\": \"abcdef123\",",
            "url = https://demo:hunter22hunter@example.org/x",
            "remote = ghp_abcDEF0123456789",
            "-----BEGIN OPENSSH PRIVATE KEY-----",
            "Authorization: Bearer abc123def456",
            "github_tokens: abc-def-ghi",
            "PrivateKey = onlyletters",
            "wifi.psk=onlyletters",
        ] {
            assert_eq!(secret_line(&format!("a = 1\n{line}\n")), Some(2), "{line}");
        }
        for line in [
            "token_color = \"background\"",
            "\"passwordChars\": false,",
            "passwordFile = /run/secrets/mail",
            "password = \"$MAIL_PASSWORD\"",
            "password_command = pass show mail/work/account1",
            "apiKey = \"\"",
            "token = true",
            "tokenizer: \"#ff00aa99bbcc\"",
            "max_tokens = 128000",
            "cookies = enabled",
            "oauth_token_url = https://example.org/oauth2/token",
        ] {
            assert_eq!(secret_line(line), None, "{line}");
        }
    }

    #[test]
    fn names_say_a_lot() {
        assert_eq!(Caution::of_program("Google-Chrome-Beta"), Some(Caution::KeepsLogins));
        assert_eq!(Caution::of_program("gh"), Some(Caution::KeepsLogins));
        assert_eq!(Caution::of_program("ghostty"), None);
        assert_eq!(Caution::of_program("gh-dash"), None);
        assert_eq!(Caution::of_program("elementary"), None);
    }
}
