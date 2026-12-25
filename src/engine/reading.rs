//! Which files Nix has read while it works out a system, sorted into what people know. Most of them belong to NixOS and
//! not to the configuration itself.

use std::path::Path;

use super::store::STORE;
use crate::paths;

/// Where a file belongs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// What somebody has written.
    Own,
    Options,
    Home,
    Packages,
    Other,
}

impl Group {
    pub const ALL: [Self; 5] = [Self::Own, Self::Options, Self::Home, Self::Packages, Self::Other];

    pub fn name(self) -> &'static str {
        match self {
            Self::Own => "Your configuration",
            Self::Options => "Options of NixOS",
            Self::Home => "Home Manager",
            Self::Packages => "Packages",
            Self::Other => "Other sources",
        }
    }

    /// "«github:NixOS/nixpkgs/23bf…»/nixos/modules/misc/ids.nix", or simply a path.
    fn of(path: &str) -> Self {
        let Some((source, inside)) = path.split_once("»/") else {
            return if path.starts_with('/') && !path.starts_with(STORE) { Self::Own } else { Self::Other };
        };
        match inside.split('/').next() {
            _ if source.contains("home-manager") => Self::Home,
            Some("nixos") => Self::Options,
            Some("pkgs" | "lib") => Self::Packages,
            _ => Self::Other,
        }
    }
}

/// How many files there are of each group.
pub type Counts = [usize; Group::ALL.len()];

#[derive(Clone, Debug, Default)]
pub struct Reading {
    counts: Counts,
    /// How many there were the last time. The number is about the same as long as nobody changes much.
    before: Counts,
    /// The last file of each group.
    last: [String; Group::ALL.len()],
}

impl Reading {
    /// Without another time to compare with, `before` has only zeros.
    pub fn new(before: Counts) -> Self {
        Self { before, ..Self::default() }
    }

    pub fn note(&mut self, path: &str) {
        let at = Group::of(path) as usize;
        self.counts[at] += 1;
        self.last[at] = short(path);
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    pub fn all(&self) -> usize {
        self.counts.iter().sum()
    }

    /// Files of a group, and the last one.
    pub fn of(&self, group: Group) -> (usize, &str) {
        (self.counts[group as usize], &self.last[group as usize])
    }

    /// How much of it is done. The number of files only fits roughly, so the last bit is left open.
    pub fn share(&self) -> Option<f64> {
        let expected: usize = self.before.iter().sum();
        (expected > 0).then(|| (self.all() as f64 / expected as f64).min(0.97))
    }
}

/// The part of a path that people know: without the store, the source or the home folder.
fn short(path: &str) -> String {
    let inside = path.strip_prefix(STORE).and_then(|rest| rest.split_once('/'));
    let inside = inside.or_else(|| path.split_once("»/"));
    let path = inside.map_or_else(|| paths::display(Path::new(path)), |(_, rest)| rest.to_string());
    path.trim_end_matches("/default.nix").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NIXPKGS: &str = "«github:NixOS/nixpkgs/23bf?narHash=sha256-Nx»";

    #[test]
    fn files_belong_somewhere() {
        for (path, group) in [
            ("/home/demo/nixos/flake.nix", Group::Own),
            (&format!("{NIXPKGS}/nixos/modules/misc/ids.nix"), Group::Options),
            (&format!("{NIXPKGS}/pkgs/by-name/mp/mpv/package.nix"), Group::Packages),
            (&format!("{NIXPKGS}/lib/types.nix"), Group::Packages),
            ("«github:nix-community/home-manager/693e»/modules/default.nix", Group::Home),
            ("«github:mangowm/mango/a1b6»/flake.nix", Group::Other),
            ("«nix-internal»/derivation-internal.nix", Group::Other),
            ("/nix/store/6wh9f09qafcnym5jy5r2jj7a2qp6yg1h-source/lib/default.nix", Group::Other),
        ] {
            assert_eq!(Group::of(path), group, "{path}");
        }
    }

    #[test]
    fn short_paths() {
        assert_eq!(short(&format!("{NIXPKGS}/nixos/modules/misc/default.nix")), "nixos/modules/misc");
        assert_eq!(short("/nix/store/6wh9f09qafcnym5jy5r2jj7a2qp6yg1h-source/lib/default.nix"), "lib");
    }

    #[test]
    fn shares_need_another_time() {
        let mut reading = Reading::default();
        reading.note("/home/demo/nixos/flake.nix");
        assert_eq!(reading.share(), None);
        let mut reading = Reading::new([1, 3, 0, 0, 0]);
        reading.note("/home/demo/nixos/flake.nix");
        reading.note("/home/demo/nixos/hosts/demo.nix");
        assert_eq!(reading.share(), Some(0.5));
        assert_eq!(reading.of(Group::Own).0, 2);
        assert_eq!(reading.of(Group::Options), (0, ""));
    }
}
