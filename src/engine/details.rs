//! What there is to know about one package, and what to know before it goes into a list of programs. All of it comes out
//! of the downloads for the index, but lies in a file of its own, because a search reads its whole file every time.

use std::{
    cmp::Ordering,
    collections::HashMap,
    fmt::Write,
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::PathBuf,
};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    index::{Entry, Meta},
    place,
};
use crate::util;

/// Changes with the format of the file.
const FORMAT: &str = "nix-manager details 1";

const SOURCES: &str = "https://github.com/NixOS/nixpkgs/blob";

/// Sets such as `python314Packages`, whose parts are found by nothing but their language.
pub(super) const LANGUAGES: [&str; 21] = [
    "agda",
    "akku",
    "beam",
    "beamMinimal",
    "chicken",
    "emacs",
    "haskell",
    "haxe",
    "idris",
    "lean",
    "lua",
    "luajit",
    "ocaml",
    "octave",
    "perl",
    "python",
    "r",
    "rocq",
    "sbcl",
    "tcl",
    "typst",
];
/// Sets such as `kodiPackages`, whose parts belong to a program.
const HOSTS: [&str; 6] = ["apacheHttpd", "kodi", "mopidy", "postgresql", "texlive", "wordpress"];
const PLUGINS: [&str; 7] =
    ["plugins", "extensions", "scripts", "modules", "components", "grammars", "providers"];
/// Programs find these in the system without any settings.
const WELCOME: [&str; 2] = ["gnomeExtensions", "fishPlugins"];

/// Words in the descriptions of programs and libraries that are about fonts, but are none.
const NO_FONT: [&str; 17] = [
    "convert",
    "editor",
    "encoding",
    "generat",
    "handling",
    "installation",
    "library",
    "loading",
    "manipulat",
    "plugin",
    "preview",
    "programs",
    "rendering",
    "sanitiz",
    "support for",
    "tool",
    "utilit",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Details {
    /// As SPDX calls it, such as `GPL-2.0-or-later`. Several are joined by commas, `AND` or `OR`.
    #[serde(skip_serializing_if = "is_empty")]
    pub licence: String,
    /// The command that starts it.
    #[serde(skip_serializing_if = "is_empty")]
    pub program: String,
    /// Names on GitHub of those who look after it.
    #[serde(skip_serializing_if = "is_empty")]
    pub maintainers: Vec<String>,
    #[serde(skip_serializing_if = "is_empty")]
    pub teams: Vec<String>,
    /// A web page that says what is new.
    #[serde(skip_serializing_if = "is_empty")]
    pub changelog: String,
    /// Known security holes, each in a few words.
    #[serde(skip_serializing_if = "is_empty")]
    pub holes: Vec<String>,
    /// Other bad news, such as that it goes away soon.
    #[serde(skip_serializing_if = "is_empty")]
    pub problems: Vec<String>,
    /// More than the one line of the index, with line breaks and marks as in Markdown.
    #[serde(skip_serializing_if = "is_empty")]
    pub description: String,
    /// It was made by its vendor and not built from its source.
    #[serde(skip_serializing_if = "is_empty")]
    pub is_ready_made: bool,
    /// What NixOS has to set it up, such as `programs.steam`. To switch that on, `.enable` comes behind it.
    #[serde(skip_serializing_if = "is_empty")]
    pub module: String,
    /// The file in Nixpkgs that makes it and the line, such as `pkgs/by-name/mp/mpv/package.nix:177`.
    #[serde(skip_serializing_if = "is_empty")]
    pub position: String,
}

/// What somebody should know before a package goes into a list.
#[derive(Clone, Debug, PartialEq)]
pub enum Caution {
    /// It does nothing there.
    NoEffect(Part),
    /// NixOS sets it up better with this module, such as `programs.steam`.
    Module(String),
}

impl Caution {
    /// The line that somebody writes into the configuration instead, if one is enough. The attribute is that of the index.
    pub fn line(&self, attribute: &str) -> Option<String> {
        match self {
            Self::Module(module) => Some(format!("{module}.enable = true;")),
            Self::NoEffect(Part::Font) => Some(format!("fonts.packages = [ pkgs.{attribute} ];")),
            Self::NoEffect(Part::Kernel) => match attribute.split_once('.') {
                Some((set, module)) if set.starts_with("linuxPackages") => {
                    Some(format!("boot.extraModulePackages = [ config.boot.kernelPackages.{module} ];"))
                }
                Some(_) => None,
                None => {
                    let kind = attribute.strip_prefix("linux")?;
                    Some(format!("boot.kernelPackages = pkgs.linuxPackages{kind};"))
                }
            },
            Self::NoEffect(Part::Library | Part::Plugin) => None,
        }
    }
}

/// Something that is no program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Only programs in the same language find it.
    Library,
    /// It belongs into the settings of another program.
    Plugin,
    /// A kernel or a part of one. These belong into `boot`.
    Kernel,
    /// Belongs into `fonts.packages`.
    Font,
}

fn is_empty<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn file(channel: &str) -> PathBuf {
    place::cache(&format!("details-{channel}.tsv"))
}

/// Whether there are details for this revision.
pub(super) fn has(channel: &str, revision: &str) -> bool {
    let mut line = String::new();
    let read = File::open(file(channel)).and_then(|file| BufReader::new(file).read_line(&mut line));
    read.is_ok() && line.trim_end() == head(revision)
}

fn head(revision: &str) -> String {
    format!("{FORMAT}\t{revision}")
}

/// The lines are sorted by their name, so this looks into the middle of what is left again and again. Reading all of it
/// would take long enough to be seen.
fn find(source: impl Read + Seek, attribute: &str) -> io::Result<Option<Details>> {
    let mut source = BufReader::new(source);
    let mut line = Vec::new();
    source.read_until(b'\n', &mut line)?;
    if !line.starts_with(FORMAT.as_bytes()) {
        return Ok(None);
    }
    // Its line begins somewhere from `low` to before `high`.
    let (mut low, mut high) = (line.len() as u64, source.seek(SeekFrom::End(0))?);
    while low < high {
        let middle = low.midpoint(high);
        source.seek(SeekFrom::Start(middle - 1))?;
        let start = middle - 1 + source.skip_until(b'\n')? as u64;
        line.clear();
        source.read_until(b'\n', &mut line)?;
        let (name, details) =
            line.split_at(line.iter().position(|byte| *byte == b'\t').unwrap_or(line.len()));
        match name.cmp(attribute.as_bytes()) {
            _ if line.is_empty() => high = middle,
            Ordering::Less => low = start + line.len() as u64,
            Ordering::Greater => high = middle,
            Ordering::Equal => return Ok(serde_json::from_slice(details).ok()),
        }
    }
    Ok(None)
}

impl Details {
    /// Looks up the details of one package. `None` until the index was updated.
    pub fn read(channel: &str, attribute: &str) -> Option<Self> {
        find(File::open(file(channel)).ok()?, attribute).ok()?
    }

    /// The web page with the file that makes it.
    pub fn source(&self, revision: &str) -> Option<String> {
        let (file, line) = self.position.rsplit_once(':')?;
        Some(format!("{SOURCES}/{revision}/{file}#L{line}"))
    }

    pub fn cautions(&self, entry: &Entry) -> Vec<Caution> {
        // Whatever has a command is a program, wherever it comes from.
        let part = if self.program.is_empty() { Part::of(entry) } else { None };
        let module = (!self.module.is_empty()).then(|| Caution::Module(self.module.clone()));
        part.map(Caution::NoEffect).into_iter().chain(module).collect()
    }

    pub(super) fn of(meta: &Meta, module: Option<&str>) -> Self {
        let text = |value: &Value| first(value).unwrap_or_default().trim().to_string();
        let names = |value: &Value, key: &str| -> Vec<String> {
            let names = list(value).iter().filter_map(|one| one[key].as_str());
            names.map(str::to_string).collect()
        };
        // Most packages without a maintainer are fine, and those that are broken or unsafe say so elsewhere.
        let is_news = |problem: &&Value| matches!(problem["kind"].as_str(), Some("removal" | "deprecated"));
        let problems = meta.problems.as_object().into_iter().flat_map(|problems| problems.values());
        Self {
            licence: licence(&meta.license),
            program: text(&meta.main_program),
            // Everything else about these people is nobody's business, above all their mail addresses.
            maintainers: names(&meta.non_team_maintainers, "github"),
            teams: names(&meta.teams, "shortName"),
            changelog: text(&meta.changelog),
            holes: list(&meta.known_vulnerabilities)
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            problems: problems
                .filter(is_news)
                .filter_map(|one| one["message"].as_str())
                .map(str::to_string)
                .collect(),
            description: text(&meta.long_description),
            is_ready_made: list(&meta.source_provenance).iter().any(|one| one["isSource"] == false),
            module: module.unwrap_or_default().to_string(),
            position: text(&meta.position),
        }
    }
}

/// Text, or the first one of a list of texts.
pub(super) fn first(value: &Value) -> Option<&str> {
    value.as_str().or_else(|| value.get(0)?.as_str())
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Licences come as a text, as one, as a list of them, joined by words, or with an exception.
fn licence(value: &Value) -> String {
    let joined = |values: &[Value], by: &str| values.iter().map(licence).collect::<Vec<_>>().join(by);
    let word = |default: &str| format!(" {} ", value["operator"].as_str().unwrap_or(default));
    match value {
        Value::String(name) => name.clone(),
        Value::Array(several) => joined(several, ", "),
        Value::Object(one) if one.contains_key("licenses") => {
            // Words inside of words need parentheses, or nobody knows what belongs together.
            let part = |one: &Value| {
                let name = licence(one);
                if one["licenses"].is_array() { format!("({name})") } else { name }
            };
            list(&one["licenses"]).iter().map(part).collect::<Vec<_>>().join(&word("AND"))
        }
        Value::Object(one) if one.contains_key("exception") => {
            [&one["license"], &one["exception"]].map(licence).join(&word("WITH"))
        }
        Value::Object(one) => {
            let name = ["spdxId", "shortName", "fullName"].iter().find_map(|key| one.get(*key)?.as_str());
            name.unwrap_or_default().to_string()
        }
        _ => String::new(),
    }
}

impl Part {
    /// What the name and the description give away. Fonts are a guess, because nothing marks them.
    fn of(entry: &Entry) -> Option<Self> {
        let set = entry.attribute.split_once('.').map_or("", |(set, _)| set);
        let kind = set.split_once("Packages").map_or("", |(kind, _)| kind);
        let kind = kind.trim_end_matches(|letter: char| letter.is_ascii_digit());
        let small = set.to_lowercase();
        match () {
            () if WELCOME.contains(&set) => None,
            () if set.starts_with("linuxPackages") || set == "linuxKernel" => Some(Self::Kernel),
            () if entry.attribute == "linux" || entry.attribute.starts_with("linux_") => Some(Self::Kernel),
            () if LANGUAGES.contains(&kind) => Some(Self::Library),
            () if HOSTS.contains(&kind) || PLUGINS.iter().any(|end| small.ends_with(end)) => {
                Some(Self::Plugin)
            }
            () => is_font(entry).then_some(Self::Font),
        }
    }
}

fn is_font(entry: &Entry) -> bool {
    let description = entry.description.to_lowercase();
    let mut words = description.split(|letter: char| !letter.is_alphanumeric());
    let is_about_fonts = words.any(|word| ["font", "fonts", "typeface", "typefaces"].contains(&word));
    let is_called_font = ["-font", "-fonts"].iter().any(|end| entry.attribute.ends_with(end));
    is_called_font && !entry.attribute.contains("-with-")
        || is_about_fonts && !NO_FONT.iter().any(|word| description.contains(word))
}

/// The file with the details, while the list of packages arrives.
pub(super) struct Writer {
    text: String,
    modules: HashMap<String, String>,
}

impl Writer {
    pub(super) fn new(revision: &str, modules: HashMap<String, String>) -> Self {
        Self { text: head(revision) + "\n", modules }
    }

    pub(super) fn add(&mut self, attribute: &str, meta: &Meta) {
        let details = Details::of(meta, self.modules.get(attribute).map(String::as_str));
        if let Ok(text) = serde_json::to_string(&details) {
            let _ = writeln!(self.text, "{attribute}\t{text}");
        }
    }

    /// They arrive like that, but nobody promises it.
    fn sorted(&self) -> String {
        let (head, rest) = self.text.split_once('\n').unwrap_or_default();
        let mut lines: Vec<&str> = rest.lines().collect();
        lines.sort_by_key(|line| line.split('\t').next());
        [head].into_iter().chain(lines).flat_map(|line| [line, "\n"]).collect()
    }

    pub(super) fn save(&self, channel: &str) -> Result<()> {
        util::write_atomic(&file(channel), self.sorted().as_bytes(), 0o600)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(text: Value) -> Meta {
        serde_json::from_value(text).unwrap()
    }

    fn entry<'a>(attribute: &'a str, description: &'a str) -> Entry<'a> {
        let (is_free, is_blocked) = (true, false);
        Entry { attribute, name: "", version: "", is_free, is_blocked, page: "", description }
    }

    #[test]
    fn what_is_kept_of_a_package() {
        let person =
            |name: &str| serde_json::json!({ "github": name, "email": "a@example.org", "name": "A B" });
        let mpv = meta(serde_json::json!({
            "license": { "spdxId": "MIT", "free": true },
            "mainProgram": "mpv",
            "nonTeamMaintainers": [person("one"), { "name": "Without a page" }, person("two")],
            "teams": [{ "shortName": "Players", "members": [person("three")] }],
            "changelog": ["https://example.org/new", "https://example.org/old"],
            "knownVulnerabilities": ["CVE-1"],
            "problems": {
                "removal": { "kind": "removal", "message": "It goes away" },
                "maintainerless": { "kind": "maintainerless", "message": "Nobody" },
            },
            "longDescription": "One\n\n- two\t\n",
            "sourceProvenance": [{ "isSource": true }, { "isSource": false }],
            "position": "pkgs/by-name/mp/mpv/package.nix:177",
        }));
        let strange = meta(serde_json::json!({
            "license": 7, "mainProgram": ["a"], "nonTeamMaintainers": "x", "teams": [1], "problems": [], "position": {},
        }));
        let mut writer = Writer::new("abc", HashMap::from([("mpv".into(), "programs.mpv".into())]));
        writer.add("mpv-x", &Meta::default());
        writer.add("mpv", &mpv);
        writer.add("strange", &strange);
        assert!(!writer.text.contains("example.org\"") && !writer.text.contains("A B"));

        let text = writer.sorted();
        let find = |text: &str, name: &str| find(io::Cursor::new(text), name).unwrap();
        let details = find(&text, "mpv").unwrap();
        let wanted = Details {
            licence: "MIT".into(),
            program: "mpv".into(),
            maintainers: vec!["one".into(), "two".into()],
            teams: vec!["Players".into()],
            changelog: "https://example.org/new".into(),
            holes: vec!["CVE-1".into()],
            problems: vec!["It goes away".into()],
            description: "One\n\n- two".into(),
            is_ready_made: true,
            module: "programs.mpv".into(),
            position: "pkgs/by-name/mp/mpv/package.nix:177".into(),
        };
        assert_eq!(details, wanted);
        let page = "https://github.com/NixOS/nixpkgs/blob/abc/pkgs/by-name/mp/mpv/package.nix#L177";
        assert_eq!(details.source("abc").as_deref(), Some(page));
        assert_eq!(details.cautions(&entry("mpv", "")), [Caution::Module("programs.mpv".into())]);
        assert_eq!(find(&text, "mpv-x"), Some(Details::default()));
        assert_eq!(find(&text, "strange").unwrap().program, "a");
        assert_eq!((find(&text, "vlc"), find("other 1\tabc\nmpv\t{}\n", "mpv")), (None, None));
    }

    #[test]
    fn every_line_is_found() {
        let mut writer = Writer::new("abc", HashMap::new());
        for number in (0..200).rev() {
            let mut meta = Meta::default();
            meta.main_program = Value::String("x".repeat(number % 7 * 40));
            writer.add(&format!("p{number}"), &meta);
        }
        let text = writer.sorted();
        for number in 0..200 {
            let found = find(io::Cursor::new(&text), &format!("p{number}")).unwrap();
            assert_eq!(found.unwrap().program.len(), number % 7 * 40);
        }
        for name in ["", "a", "p1x", "z"] {
            assert_eq!(find(io::Cursor::new(&text), name).unwrap(), None);
        }
    }

    #[test]
    fn licences_in_all_forms() {
        let one = |name: &str| serde_json::json!({ "licenseType": "simple", "spdxId": name });
        let several = |by: &str, names: [Value; 2]| serde_json::json!({ "operator": by, "licenses": names });
        let except =
            serde_json::json!({ "operator": "WITH", "license": one("GPL"), "exception": one("Classpath") });
        for (value, wanted) in [
            (serde_json::json!("mit"), "mit"),
            (one("MIT"), "MIT"),
            (serde_json::json!({ "shortName": "publicDomain", "fullName": "Public Domain" }), "publicDomain"),
            (serde_json::json!([one("MIT"), one("BSD")]), "MIT, BSD"),
            (
                several("AND", [one("MIT"), several("OR", [one("BSD"), except])]),
                "MIT AND (BSD OR GPL WITH Classpath)",
            ),
            (Value::Null, ""),
        ] {
            assert_eq!(licence(&value), wanted);
        }
    }

    #[test]
    fn what_does_nothing_in_a_list() {
        for (attribute, description, wanted) in [
            ("python314Packages.requests", "HTTP library", Some(Part::Library)),
            ("perl5Packages.URI", "", Some(Part::Library)),
            ("vimPlugins.telescope-nvim", "", Some(Part::Plugin)),
            ("obs-studio-plugins.wlrobs", "", Some(Part::Plugin)),
            ("kodiPackages.netflix", "", Some(Part::Plugin)),
            ("linuxPackages_latest.nvidia_x11", "", Some(Part::Kernel)),
            ("linux_zen", "", Some(Part::Kernel)),
            ("linux-manual", "", None),
            ("inter", "Typeface specially designed for user interfaces", Some(Part::Font)),
            ("adwaita-fonts", "Adwaita Sans", Some(Part::Font)),
            ("fontforge", "Font editor", None),
            ("lilypond-with-fonts", "Music typesetting system", None),
            ("gnomeExtensions.caffeine", "", None),
            ("kdePackages.breeze-icons", "Icons", None),
            ("mpv", "Media player", None),
        ] {
            let wanted: Vec<Caution> = wanted.map(Caution::NoEffect).into_iter().collect();
            assert_eq!(Details::default().cautions(&entry(attribute, description)), wanted, "{attribute}");
        }
        let program = Details { program: "black".into(), ..Details::default() };
        assert!(program.cautions(&entry("python314Packages.black", "")).is_empty());
    }

    #[test]
    fn what_to_write_instead() {
        let no_effect = |part, attribute| Caution::NoEffect(part).line(attribute).unwrap_or_default();
        assert_eq!(
            Caution::Module("programs.steam".into()).line("steam").unwrap(),
            "programs.steam.enable = true;"
        );
        assert_eq!(no_effect(Part::Font, "inter"), "fonts.packages = [ pkgs.inter ];");
        assert_eq!(no_effect(Part::Kernel, "linux_zen"), "boot.kernelPackages = pkgs.linuxPackages_zen;");
        assert_eq!(
            no_effect(Part::Kernel, "linuxPackages_latest.nvidia_x11"),
            "boot.extraModulePackages = [ config.boot.kernelPackages.nvidia_x11 ];"
        );
        assert_eq!(no_effect(Part::Kernel, "linuxKernel.kernels.linux_7_3"), "");
        assert_eq!(no_effect(Part::Library, "python314Packages.requests"), "");
    }
}
