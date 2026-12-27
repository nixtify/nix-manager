//! Calls files, packages and servers by the names that people know. Nix names them by where they are in its store.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use super::{nixlog, store};
use crate::paths;

/// Where Nix puts the tests, packages and modules of nixpkgs.
const NIXPKGS: [&str; 5] = ["pkgs/", "nixos/", "lib/", "maintainers/", "ci/"];

/// What is known about the configuration that Nix is working on.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub folder: PathBuf,
    /// Whether there is no way out of this computer at all.
    pub is_offline: bool,
}

/// Where Linux lists the ways to other computers.
const ROUTES: [&str; 2] = ["/proc/net/route", "/proc/net/ipv6_route"];

/// Whether there is a way to everywhere. It is the one that begins with nothing but zeros.
fn has_way_out(routes: &str) -> bool {
    routes.lines().any(|line| {
        let mut words = line.split_whitespace();
        let (first, second) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
        // In the list for IPv6 the target comes first, and what never leaves the computer is in there as well.
        let is_target = |word: &str| word.len() >= 8 && word.bytes().all(|byte| byte == b'0');
        !line.ends_with(" lo") && (is_target(second) || (is_target(first) && second == "00"))
    })
}

/// The part of a path after the source that it belongs to: "/nix/store/2a9n…-source/hosts/desk.nix" → "hosts/desk.nix"
pub(super) fn inside_source(path: &str) -> Option<&str> {
    let (source, rest) = path
        .strip_prefix(store::STORE)
        .and_then(|rest| rest.split_once('/'))
        .or_else(|| path.split_once("»/"))?;
    (source.ends_with("-source") || path.starts_with('«')).then_some(rest)
}

impl Known {
    /// Without a configuration, for messages that have nothing to do with one.
    pub fn here() -> Self {
        let lists: Vec<String> = ROUTES.iter().filter_map(|path| fs::read_to_string(path).ok()).collect();
        // Where Linux does not tell, nobody claims anything. Tests have to say the same everywhere, and Nix runs them
        // without a network.
        let is_offline = !cfg!(test) && !lists.is_empty() && !lists.iter().any(|list| has_way_out(list));
        Self { folder: PathBuf::new(), is_offline }
    }

    /// "/nix/store/2a9n…-source/hosts/desk.nix" → "hosts/desk.nix"
    pub fn file(&self, path: &str) -> String {
        if let Some(rest) = inside_source(path).or_else(|| (!path.starts_with('/')).then_some(path)) {
            return rest.into();
        }
        // Nix writes some paths with two slashes at the start.
        let path = Path::new("/").join(path.trim_start_matches('/'));
        match path.strip_prefix(&self.folder) {
            Ok(rest) if !self.folder.as_os_str().is_empty() && !rest.as_os_str().is_empty() => {
                rest.display().to_string()
            }
            _ => paths::display(&path),
        }
    }

    /// "/home/demo/nix/host.nix:3:23" → "host.nix:3"
    pub fn place(&self, place: &str) -> String {
        match place.rsplitn(3, ':').collect::<Vec<_>>()[..] {
            [_, line, path] => format!("{}:{line}", self.file(path)),
            _ => self.file(place),
        }
    }

    /// Whether a file belongs to the configuration, and not to one of its sources.
    pub fn is_own(&self, path: &str) -> bool {
        match inside_source(path) {
            Some(rest) if path.starts_with('/') => {
                self.is_there(rest) || !NIXPKGS.iter().any(|folder| rest.starts_with(folder))
            }
            Some(_) => false,
            None => path.starts_with('/') && Path::new(path).starts_with(&self.folder),
        }
    }

    /// Whether the folder has this file, whatever Git and Nix think about it.
    pub fn is_there(&self, path: &str) -> bool {
        !self.folder.as_os_str().is_empty() && self.folder.join(inside_source(path).unwrap_or(path)).exists()
    }

    /// Whether a file belongs to another repository inside of this one.
    pub fn is_in_submodule(&self, path: &str) -> bool {
        let list = fs::read_to_string(self.folder.join(".gitmodules")).unwrap_or_default();
        let path = Path::new(inside_source(path).unwrap_or(path));
        list.lines().any(|line| {
            let folder =
                line.trim().strip_prefix("path").and_then(|rest| rest.trim_start().strip_prefix('='));
            folder.is_some_and(|folder| path.starts_with(folder.trim()))
        })
    }

    /// The only line in which a file of the configuration sets an option. Nix names just the file.
    pub fn line_of(&self, path: &str, option: &str) -> Option<usize> {
        let text = fs::read_to_string(self.folder.join(inside_source(path).unwrap_or(path))).ok()?;
        let last = option.rsplit('.').next()?;
        [option, last].iter().find_map(|name| {
            let sets = |line: &str| {
                let start = line.trim_start().strip_prefix(name).map(str::trim_start);
                start.is_some_and(|rest| rest.starts_with(['=', '.']))
            };
            let mut lines = text.lines().enumerate().filter(|(_, line)| sets(line)).map(|(at, _)| at + 1);
            lines.next().filter(|_| lines.next().is_none())
        })
    }

    /// Text without the folders that say nothing to people.
    pub fn text(&self, text: &str) -> String {
        let mut clean = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = [store::STORE, "«"].iter().filter_map(|start| rest.find(start)).min() {
            clean.push_str(&rest[..at]);
            rest = &rest[at..];
            let end = rest.find([' ', '\n', '\'', '"', '`']).unwrap_or(rest.len());
            match inside_source(&rest[..end]) {
                Some(inside) => clean.push_str(inside),
                None => clean.push_str(&rest[..end]),
            }
            rest = &rest[end..];
        }
        clean.push_str(rest);
        let folder = self.folder.display().to_string();
        if folder.len() > 1 { clean.replace(&format!("{folder}/"), "") } else { clean }
    }
}

/// "/nix/store/4q77…-mpv-0.42.0.drv" → "mpv 0.42.0"
pub fn package(path: &str) -> String {
    let (name, version) = store::split_name(path.trim_end_matches("^out"));
    let mut version = version.strip_suffix(".drv").unwrap_or(version);
    while store::is_archive(version) {
        version = version.rsplit_once('.').map_or("", |(start, _)| start.trim_end_matches(".tar"));
    }
    format!("{name} {version}").trim_end().into()
}

/// What a path has below the folder of its package: "/nix/store/4q77…-mpv-0.42.0/bin/mpv" → "bin/mpv"
pub fn inside_package(path: &str) -> &str {
    path.strip_prefix(store::STORE).and_then(|rest| rest.split_once('/')).map_or(path, |(_, rest)| rest)
}

/// The server of an address: "https://cache.nixos.org/nar/x" → "cache.nixos.org"
pub fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let rest = rest.split(['/', '?', ' ', ';']).next().unwrap_or(rest);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    // "git@github.com:owner/repo", and a port says nothing to people.
    rest.split(':').next().unwrap_or(rest)
}

/// The kind of computer behind "aarch64-linux".
pub fn processor(system: &str) -> String {
    match system {
        "aarch64-linux" => "computers with an ARM processor".into(),
        "x86_64-linux" => "computers with an Intel or AMD processor".into(),
        "aarch64-darwin" | "x86_64-darwin" => "macOS".into(),
        _ => system.into(),
    }
}

/// What an option takes: "16 bit unsigned integer; between 0 and 65535 (both inclusive)" → "a number between 0 and 65535"
pub fn kind(text: &str) -> String {
    let text = text.replace(" (both inclusive)", "");
    match text.split_once("; between ") {
        Some((_, range)) => format!("a number between {range}"),
        _ => text
            .split(" matching the pattern ")
            .next()
            .unwrap_or(&text)
            .replace("string", "text in the right form"),
    }
}

/// "7200" → "2 h 00 min"
pub fn time(seconds: &str) -> String {
    seconds.parse().map_or_else(|_| seconds.into(), |seconds| nixlog::duration(Duration::from_secs(seconds)))
}

/// "one, two and 3 more"
pub fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, two, rest @ ..] => format!("{one}, {two} and {} more", rest.len()),
    }
}

/// "12.3 GB", with the units that disks are sold in.
pub fn size(bytes: u64) -> String {
    let (mut number, mut unit) = (bytes as f64, "bytes");
    for next in ["kB", "MB", "GB", "TB"] {
        if number < 1000.0 {
            break;
        }
        (number, unit) = (number / 1000.0, next);
    }
    if unit == "bytes" || number >= 100.0 {
        format!("{number:.0} {unit}")
    } else {
        format!("{number:.1} {unit}")
    }
}

/// Starts with a capital letter and has a full stop.
pub fn sentence(text: &str) -> String {
    ended(&capital(text.trim()))
}

pub fn ended(text: &str) -> String {
    let text = text.trim().trim_end_matches(';');
    if text.is_empty() || text.ends_with(['.', '!', '?', ':']) { text.into() } else { format!("{text}.") }
}

pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map_or_else(String::new, |first| first.to_uppercase().collect::<String>() + letters.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::Scratch;

    const SOURCE: &str = "/nix/store/2a9ndycl5khjjxsbb9dyflq4q9382rsi-source";

    #[test]
    fn files_have_the_names_that_people_gave_them() {
        let known = Known { folder: "/home/demo/nix".into(), ..Known::default() };
        assert_eq!(known.file(&format!("{SOURCE}/hosts/desk.nix")), "hosts/desk.nix");
        assert_eq!(known.place("/home/demo/nix/host.nix:3:23"), "host.nix:3");
        assert_eq!(
            known.place("«github:NixOS/nixpkgs/23bf?narHash=sha256-N»/lib/lists.nix:8:1"),
            "lib/lists.nix:8"
        );
        assert_eq!(known.file("//etc/nixos/a.nix"), "/etc/nixos/a.nix");
        let text = format!(
            "In `{SOURCE}/host.nix': \"/nix/store/2a9ndycl5khjjxsbb9dyflq4q9382rsi-mpv\"\n/home/demo/nix/a"
        );
        assert_eq!(
            known.text(&text),
            "In `host.nix': \"/nix/store/2a9ndycl5khjjxsbb9dyflq4q9382rsi-mpv\"\na"
        );
        assert!(known.is_own(&format!("{SOURCE}/host.nix")) && known.is_own("/home/demo/nix/host.nix"));
        assert!(!known.is_own(&format!("{SOURCE}/lib/lists.nix")) && !known.is_own("«github:a/b»/host.nix"));
    }

    #[test]
    fn the_line_of_an_option() {
        let scratch = Scratch::new("known");
        let text = "{\n  services.sshd.enable = true;\n  networking = {\n    hostName = \"a\";\n  };\n  a.enable = 1;\n}\n";
        fs::write(scratch.0.join("host.nix"), text).unwrap();
        fs::write(scratch.0.join(".gitmodules"), "[submodule \"x\"]\n\tpath = secrets\n\turl = y\n").unwrap();
        let known = Known { folder: scratch.0.clone(), ..Known::default() };
        let line = |option| known.line_of(&format!("{SOURCE}/host.nix"), option);
        assert_eq!(line("services.sshd.enable"), Some(2));
        assert_eq!(line("networking.hostName"), Some(4));
        // More than one line could be meant, or none.
        assert_eq!((line("b.enable"), line("sound.volume")), (None, None));
        assert!(known.is_there("host.nix") && !known.is_there("gone.nix"));
        assert!(known.is_in_submodule("secrets/a.nix") && !known.is_in_submodule("secrets.nix"));
    }

    #[test]
    fn a_way_out() {
        let head = "Iface\tDestination\tGateway \tFlags\n";
        assert!(!has_way_out(head) && !has_way_out(&format!("{head}eth0\t0002A8C0\t00000000\t0001\n")));
        assert!(has_way_out(&format!("{head}eth0\t00000000\t0102A8C0\t0003\n")));
        let zeros = "0".repeat(32);
        assert!(!has_way_out(&format!(
            "{zeros} 00 {zeros} 00 {zeros} ffffffff 00000001 00000000 00200200       lo"
        )));
        assert!(has_way_out(&format!(
            "{zeros} 00 {zeros} 00 fe80{zeros} 00000400 00000001 00000000 00000003     eth0"
        )));
    }

    #[test]
    fn packages_and_servers() {
        let path = "/nix/store/2a9ndycl5khjjxsbb9dyflq4q9382rsi-tool-3.1";
        assert_eq!(package(&format!("{path}.tar.gz.drv")), "tool 3.1");
        assert_eq!(package(&format!("{path}.drv^out")), "tool 3.1");
        assert_eq!(package("hello-2.12.3"), "hello 2.12.3");
        assert_eq!(package("/nix/store/2a9ndycl5khjjxsbb9dyflq4q9382rsi-generated.nix.drv"), "generated.nix");
        assert_eq!(inside_package(&format!("{path}/bin/tool")), "bin/tool");
        assert_eq!(host("https://cache.nixos.org/nar/x"), "cache.nixos.org");
        assert_eq!(host("ssh://git@example.org:22/a/b"), "example.org");
        assert_eq!(host("git@github.com:a/b"), "github.com");
        assert_eq!(kind("null or string matching the pattern ^$"), "null or text in the right form");
        assert_eq!(names(&["a", "b", "c", "d"].map(String::from)), "a, b and 2 more");
        assert_eq!((sentence("it broke"), sentence("Why?")), ("It broke.".into(), "Why?".into()));
    }
}
