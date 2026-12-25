//! Which source most likely brought a problem, so that everything else can be updated without it.

use super::{
    index::Index,
    lock::{Input, Origin},
    store,
};

/// Shorter names say nothing, because they are a part of too many others.
const SHORTEST: usize = 4;

/// One of the sources that are new. Without a good reason to suspect one of them, it is none.
///
/// `message` is what Nix said about the cause, `package` the path of what could not be built, and `is_nixpkgs` whether
/// the message is one of those that only nixpkgs has.
pub fn source(updated: &[Input], message: &str, package: Option<&str>, is_nixpkgs: bool) -> Option<String> {
    let nixpkgs = || only(updated.iter().filter(|input| input.origin.is_nixpkgs()));
    let (name, version) = package.map(store::split_name).unwrap_or_default();
    let is_package = !version.is_empty();
    let found = only(updated.iter().filter(|input| is_named(&input.origin, message)))
        .or_else(|| only(updated.iter().filter(|input| is_package && is_called(input, name))))
        .or_else(|| nixpkgs().filter(|_| is_nixpkgs))
        .or_else(|| nixpkgs().filter(|input| is_package && has(input, name, version)));
    found.map(|input| input.name.clone())
}

/// The source with this address.
pub fn at(inputs: &[Input], address: &str) -> Option<String> {
    only(inputs.iter().filter(|input| is_named(&input.origin, address))).map(|input| input.name.clone())
}

/// Two suspects are as good as none.
fn only<'a>(mut found: impl Iterator<Item = &'a Input>) -> Option<&'a Input> {
    found.next().filter(|_| found.next().is_none())
}

/// Whether a text has the address of a source.
fn is_named(origin: &Origin, text: &str) -> bool {
    match origin {
        Origin::Forge { owner, repo, .. } => {
            let text = text.to_lowercase();
            let name = format!("{owner}/{repo}").to_lowercase();
            text.match_indices(&name).any(|(at, _)| {
                let next = text[at + name.len()..].chars().next();
                next.is_none_or(|next| !next.is_alphanumeric() && !"-_.".contains(next))
            })
        }
        Origin::Git { url, .. } => text.contains(url.trim_start_matches("git+").trim_end_matches(".git")),
        Origin::Fixed => false,
    }
}

/// Whether a package has the name of a source. Most sources are the home of a single program.
fn is_called(input: &Input, package: &str) -> bool {
    let repo = match &input.origin {
        Origin::Forge { repo, .. } => repo.as_str(),
        _ => "",
    };
    let is_in = |name: &str| name.len() >= SHORTEST && package.to_lowercase().contains(&name.to_lowercase());
    !input.origin.is_nixpkgs() && (is_in(&input.name) || is_in(repo))
}

/// Whether the package is from this version of nixpkgs, as far as the last list of packages knows.
fn has(input: &Input, name: &str, version: &str) -> bool {
    input.origin.branch().and_then(Index::recall).is_some_and(|index| index.has(name, version))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, url: &str) -> Input {
        Input { name: name.into(), origin: Origin::from_url(url), ..Input::default() }
    }

    #[test]
    fn only_with_a_reason() {
        let updated = [
            input("nixpkgs", "github:NixOS/nixpkgs/nixos-none"),
            input("bar", "github:someone/noctalia"),
            input("editor", "github:other/editor"),
        ];
        let blame = |message: &str, package: Option<&str>, is_nixpkgs| {
            source(&updated, message, package, is_nixpkgs).unwrap_or_default()
        };
        assert_eq!(blame("at «github:NixOS/nixpkgs/23bf»/lib/lists.nix:1:2:", None, false), "nixpkgs");
        assert_eq!(blame("fetching 'github:other/editor'", None, true), "editor");
        assert_eq!(blame("fetching 'github:other/editor-themes'", None, false), "");
        assert_eq!(blame("", Some("noctalia-shell-5.1.drv"), false), "bar");
        // Only settings, which are made from everything.
        assert_eq!(blame("", Some("noctalia-config.drv"), false), "");
        assert_eq!(blame("", Some("mesa-26.3.drv"), false), "");
        assert_eq!(blame("", Some("mesa-26.3.drv"), true), "nixpkgs");
        assert_eq!(blame("someone/noctalia and other/editor", None, false), "");
    }
}
