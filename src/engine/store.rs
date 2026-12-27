//! What is in the Nix store: names, sizes and what needs what.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::Path,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::{place, run};
use crate::util;

pub const STORE: &str = "/nix/store/";

/// Endings that name a part of a package and not another package.
const OUTPUTS: [&str; 18] = [
    "bin", "data", "debug", "dev", "devdoc", "dist", "doc", "info", "lib", "lib32", "lib64", "libgcc", "man",
    "modules", "out", "static", "terminfo", "tools",
];

pub const COMPLETIONS: &str = "_fish-completions";

const ARCHIVES: [&str; 7] = [".tar.xz", ".tar.gz", ".tar.bz2", ".tar.zst", ".tgz", ".zip", ".crate"];

/// Splits the name of a store path into the package and its version, as Nix does: the version starts at the first dash
/// that no letter follows. Things without a version, such as settings, have an empty one.
pub fn split_name(path: &str) -> (&str, &str) {
    let name = path.strip_prefix(STORE).unwrap_or(path);
    let name = name.split('/').next().unwrap_or(name);
    let name = match name.split_at_checked(32) {
        Some((hash, rest)) if rest.starts_with('-') && !hash.contains('-') => &rest[1..],
        _ => name,
    };
    let name = name.strip_suffix(".drv").unwrap_or(name);
    // Made from the manual of a package for the shell fish, and called after its version.
    let name = name.strip_suffix(COMPLETIONS).unwrap_or(name);
    let bytes = name.as_bytes();
    let start = (1..bytes.len()).find(|&at| bytes[at - 1] == b'-' && !bytes[at].is_ascii_alphabetic());
    let Some(start) = start.filter(|&at| bytes[at].is_ascii_digit()) else { return (strip_output(name), "") };
    let mut version = &name[start..];
    // "3.10-bin" is version 3.10, and "7.2.2-modules-shrunk" is version 7.2.2.
    while let Some((rest, end)) = version.rsplit_once('-') {
        if end.is_empty() || !end.bytes().all(|byte| byte.is_ascii_lowercase()) && !OUTPUTS.contains(&end) {
            break;
        }
        version = rest;
    }
    (&name[..start - 1], version)
}

/// Which part of a package something is: "lib" for `nghttp2-1.70.0-lib`. The main part has no name of its own.
pub fn output(path: &str) -> &str {
    let (name, version) = split_name(path);
    let end = if version.is_empty() { name } else { version };
    let rest = path.rsplit_once(end).map_or("", |(_, rest)| rest);
    rest.strip_suffix(".drv").unwrap_or(rest).trim_start_matches(['-', '_'])
}

/// Whether something is a collection of what people chose.
pub(super) fn is_choice(name: &str) -> bool {
    matches!(name, "system-path" | "home-manager-path" | "user-environment")
}

fn strip_output(name: &str) -> &str {
    match name.rsplit_once('-') {
        Some((rest, end)) if OUTPUTS.contains(&end) && !rest.is_empty() => rest,
        _ => name,
    }
}

/// The package that a path counts for, and the version of it.
pub fn package_of(path: &str) -> (String, &str) {
    let (name, version) = split_name(path);
    // What something was built from is no other version of it.
    match ARCHIVES.iter().find_map(|end| version.strip_suffix(end)) {
        Some(version) => (format!("{name} source"), version),
        None => (name.to_string(), version),
    }
}

/// Whether a version ends like something that was downloaded to build from.
pub fn is_archive(version: &str) -> bool {
    ARCHIVES.iter().any(|end| version.ends_with(end))
}

/// What each of these recipes needs directly.
pub(super) type Needs = BTreeMap<String, Vec<String>>;

/// Asks for it. Only about these recipes, because everything below a system would take seconds.
pub(super) fn needs(recipes: &[String]) -> Result<Needs> {
    let answer = Graph::ask(&["--stdin"], &recipes.join("\n"))?;
    let whole = |name: &str| [STORE, name].concat();
    let infos = Graph::parse(&answer)?.into_iter();
    let node = |(name, info): (&str, Option<Info>)| {
        Some((whole(name), info?.needs.into_iter().map(whole).collect()))
    };
    Ok(infos.filter_map(node).collect())
}

struct Node {
    path: Box<str>,
    size: u64,
    needs: Box<[u32]>,
}

/// A part of the store, or all of it.
#[derive(Default)]
pub struct Graph {
    /// In the order of their paths.
    nodes: Vec<Node>,
}

/// Which nodes of a graph are meant.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Set(Vec<u64>);

impl Set {
    fn with_room(count: usize) -> Self {
        Self(vec![0; count.div_ceil(64)])
    }

    pub fn has(&self, node: u32) -> bool {
        self.0.get(node as usize / 64).is_some_and(|word| word >> (node % 64) & 1 == 1)
    }

    /// Adds a node and says whether it is new.
    fn add(&mut self, node: u32) -> bool {
        let word = &mut self.0[node as usize / 64];
        let is_new = *word >> (node % 64) & 1 == 0;
        *word |= 1 << (node % 64);
        is_new
    }

    pub fn join(&mut self, other: &Self) {
        for (word, other) in self.0.iter_mut().zip(&other.0) {
            *word |= other;
        }
    }

    pub fn without(&self, other: &Self) -> Self {
        Self(self.0.iter().zip(&other.0).map(|(word, other)| word & !other).collect())
    }

    /// What is in this one and in the other one.
    pub fn both(&self, other: &Self) -> Self {
        Self(self.0.iter().zip(&other.0).map(|(word, other)| word & other).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|word| *word == 0)
    }

    fn nodes(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().enumerate().flat_map(|(index, &word)| {
            (0..64).filter(move |bit| word >> bit & 1 == 1).map(move |bit| index as u32 * 64 + bit)
        })
    }
}

/// What Nix says about a path. All names are pieces of the text that says it, because a large store has millions of them.
#[derive(Deserialize)]
struct Info<'a> {
    #[serde(default, rename = "narSize")]
    size: u64,
    #[serde(default, borrow, rename = "references")]
    needs: Vec<&'a str>,
}

/// By the name in the folder. `None` for what is there but not finished.
type Infos<'a> = BTreeMap<&'a str, Option<Info<'a>>>;

impl Graph {
    /// Asks Nix once about all of these paths and everything below them. That takes milliseconds, while one question
    /// for each would take seconds.
    pub fn of(roots: &[&str]) -> Result<Self> {
        let mut arguments = vec!["--recursive"];
        arguments.extend(roots);
        Ok(Self::build(&Self::parse(&Self::ask(&arguments, "")?)?))
    }

    /// The whole store. What a path needs never changes, so only paths that are new since the last time are asked for.
    /// That is the difference between many seconds and a moment.
    pub fn everything() -> Result<Self> {
        let file = place::cache("store.tsv");
        let text = fs::read_to_string(&file).unwrap_or_default();
        let known = Self::recall(&text);
        let names = fs::read_dir(STORE).context("Cannot look into the store")?.flatten();
        // Everything in there starts with 32 letters that are the same for the same content.
        let here: HashSet<String> = names
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.as_bytes().get(32) == Some(&b'-'))
            .collect();
        let is_new = |name: &&String| !known.contains_key(name.as_str());
        let new: Vec<String> = here.iter().filter(is_new).map(|name| format!("{STORE}{name}\n")).collect();
        let (answer, mut infos) = match new.len() {
            0 => ("{}".into(), known),
            count if count * 3 > here.len() => (Self::ask(&["--all"], "")?, Infos::new()),
            _ => (Self::ask(&["--stdin"], &new.concat())?, known),
        };
        infos.extend(Self::parse(&answer)?);
        infos.retain(|name, _| here.contains(*name));
        if !new.is_empty() {
            // Without this file the next time only takes longer.
            let _ = util::write_atomic(&file, Self::write_down(&infos).as_bytes(), 0o600);
        }
        Ok(Self::build(&infos))
    }

    fn write_down(infos: &Infos) -> String {
        let mut text = String::new();
        for (name, info) in infos {
            text.push_str(name);
            match info {
                Some(info) => {
                    text.push_str(&format!("\t{}", info.size));
                    for other in &info.needs {
                        text.push('\t');
                        text.push_str(other);
                    }
                }
                None => text.push_str("\t-"),
            }
            text.push('\n');
        }
        text
    }

    fn recall(text: &str) -> Infos<'_> {
        let read = |line| {
            let mut parts = str::split(line, '\t');
            let name = parts.next()?;
            // What was not finished back then can be there by now, so it is asked for again.
            let size = parts.next()?.parse().ok()?;
            Some((name, Some(Info { size, needs: parts.collect() })))
        };
        text.lines().filter_map(read).collect()
    }

    fn ask(arguments: &[&str], input: &str) -> Result<String> {
        let start = ["path-info", "--offline", "--json"];
        let modern = [&start[..], &["--json-format", "1"], arguments].concat();
        run::read_with(run::nix(&modern), input).or_else(|error| {
            // Versions before 2.33 have only one format and do not know the option.
            let words = error.to_string();
            if words.contains("json-format") {
                run::read_with(run::nix(&[&start[..], arguments].concat()), input)
            } else {
                Err(error)
            }
        })
    }

    fn parse(text: &str) -> Result<Infos<'_>> {
        fn name(path: &str) -> &str {
            path.strip_prefix(STORE).unwrap_or(path)
        }
        // Paths that are not valid come as `null`.
        let mut infos: Infos =
            serde_json::from_str(text).context("Nix described the store in a way that is not known yet")?;
        let needs = infos.values_mut().flatten().flat_map(|info| &mut info.needs);
        needs.for_each(|other| *other = name(other));
        Ok(infos.into_iter().map(|(path, info)| (name(path), info)).collect())
    }

    fn build(infos: &Infos) -> Self {
        let whole = || infos.iter().filter_map(|(name, info)| Some((*name, info.as_ref()?))).zip(0..);
        let places: HashMap<&str, u32> = whole().map(|((name, _), place)| (name, place)).collect();
        let node = |((name, info), place): ((&str, &Info), u32)| {
            let needs = info.needs.iter().filter_map(|other| places.get(other).copied());
            Node {
                path: [STORE, name].concat().into(),
                size: info.size,
                needs: needs.filter(|&other| other != place).collect(),
            }
        };
        Self { nodes: whole().map(node).collect() }
    }

    fn place(&self, path: &str) -> Option<u32> {
        self.nodes.binary_search_by(|node| (*node.path).cmp(path)).ok().map(|place| place as u32)
    }

    pub fn has(&self, path: &str) -> bool {
        self.place(path).is_some()
    }

    /// What the path itself takes, without what it needs.
    pub fn size_of(&self, path: &str) -> u64 {
        self.place(path).map_or(0, |place| self.nodes[place as usize].size)
    }

    /// Whether a path is in a set.
    pub fn is_in(&self, set: &Set, path: &str) -> bool {
        self.place(path).is_some_and(|place| set.has(place))
    }

    pub fn count(&self) -> usize {
        self.nodes.len()
    }

    pub fn nothing(&self) -> Set {
        Set::with_room(self.nodes.len())
    }

    pub fn all(&self) -> Set {
        let mut all = self.nothing();
        (0..self.nodes.len() as u32).for_each(|node| _ = all.add(node));
        all
    }

    /// Everything that these paths need, and they themselves.
    pub fn below<'a>(&self, roots: impl IntoIterator<Item = &'a str>) -> Set {
        self.below_without(roots, |_, _| false)
    }

    /// The same, as if some paths did not need some others.
    fn below_without<'a>(
        &self,
        roots: impl IntoIterator<Item = &'a str>,
        is_cut: impl Fn(u32, u32) -> bool,
    ) -> Set {
        let mut found = self.nothing();
        let mut open: Vec<u32> = roots.into_iter().filter_map(|root| self.place(root)).collect();
        while let Some(node) = open.pop() {
            if found.add(node) {
                let needs = self.nodes[node as usize].needs.iter();
                open.extend(needs.filter(|&&other| !found.has(other) && !is_cut(node, other)));
            }
        }
        found
    }

    fn name(&self, node: u32) -> &str {
        split_name(&self.nodes[node as usize].path).0
    }

    /// Everything below a path from near to far, each with the one that it was reached from.
    fn ways(&self, root: u32) -> (Vec<u32>, HashMap<u32, u32>) {
        let (mut order, mut from) = (vec![root], HashMap::new());
        let mut at = 0;
        while let Some(&node) = order.get(at) {
            for &other in &self.nodes[node as usize].needs {
                if other != root && !from.contains_key(&other) {
                    from.insert(other, node);
                    order.push(other);
                }
            }
            at += 1;
        }
        (order, from)
    }

    /// See `reason`.
    fn reason(&self, system: &str, package: &str) -> Option<Reason> {
        let (order, from) = self.ways(self.place(system)?);
        let is_meant = |node: u32| self.name(node) == package;
        let is_chosen = |above: u32, node: u32| is_choice(self.name(above)) && is_meant(node);
        // Somebody's choice says more than a part of the system that happens to be as near.
        let choice = order
            .iter()
            .copied()
            .find(|&above| self.nodes[above as usize].needs.iter().any(|&node| is_chosen(above, node)));
        // One package can be there in several parts, such as its manual.
        let parts: Vec<u32> = order.iter().copied().filter(|&node| is_meant(node)).collect();
        let end = choice.or(parts.first().copied())?;
        let up = std::iter::successors(Some(end), |node| from.get(node).copied());
        let mut way: Vec<String> = up.map(|node| self.name(node).to_string()).collect();
        // The first one is the system itself.
        way.pop();
        way.reverse();
        way.extend(choice.map(|_| package.to_string()));
        let size = self.size(&self.below(parts.iter().map(|&node| &*self.nodes[node as usize].path)));
        let all = || self.size(&self.below([system]));
        let freed = choice.map(|_| all() - self.size(&self.below_without([system], is_chosen)));
        Some(Reason { way, size, freed })
    }

    pub fn size(&self, set: &Set) -> u64 {
        set.nodes().map(|node| self.nodes[node as usize].size).sum()
    }

    pub fn total(&self) -> u64 {
        self.nodes.iter().map(|node| node.size).sum()
    }

    /// The packages in a set.
    pub fn packages(&self, set: &Set) -> Packages {
        let mut packages = Packages::default();
        for node in set.nodes() {
            let node = &self.nodes[node as usize];
            let (name, version) = package_of(&node.path);
            let is_choice = is_choice(&name);
            let package = packages.0.entry(name).or_default();
            package.size += node.size;
            package.paths.insert(node.path.to_string());
            if !version.is_empty() {
                package.versions.insert(version.to_string());
            }
            // What people chose hangs directly below one of these.
            if is_choice {
                for &chosen in &node.needs {
                    packages.1.insert(split_name(&self.nodes[chosen as usize].path).0.to_string());
                }
            }
        }
        packages
    }
}

/// A part of the store seen from below: who needs what.
pub struct Above<'a> {
    graph: &'a Graph,
    above: HashMap<u32, Vec<u32>>,
    /// What somebody has chosen.
    chosen: Set,
}

impl<'a> Above<'a> {
    pub fn new(graph: &'a Graph, within: &Set) -> Self {
        let (mut above, mut chosen) = (HashMap::<u32, Vec<u32>>::new(), graph.nothing());
        for node in within.nodes() {
            let is_choice = is_choice(graph.name(node));
            for &other in &graph.nodes[node as usize].needs {
                if is_choice {
                    chosen.add(other);
                } else {
                    above.entry(other).or_default().push(node);
                }
            }
        }
        Self { graph, above, chosen }
    }

    /// The names of all that somebody has chosen and that needs one of these paths, the nearest first.
    pub fn choices(&self, paths: &[String]) -> Vec<String> {
        let mut seen = self.graph.nothing();
        let mut order: Vec<u32> = paths.iter().filter_map(|path| self.graph.place(path)).collect();
        order.retain(|&node| seen.add(node));
        let (mut at, mut names) = (0, Vec::new());
        while let Some(&node) = order.get(at) {
            let name = self.graph.name(node);
            if self.chosen.has(node) && !names.iter().any(|other| other == name) {
                names.push(name.to_string());
            }
            order.extend(self.above.get(&node).into_iter().flatten().filter(|&&other| seen.add(other)));
            at += 1;
        }
        names
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Package {
    pub versions: BTreeSet<String>,
    pub size: u64,
    pub(super) paths: BTreeSet<String>,
}

impl Package {
    /// How many paths it has.
    pub fn count(&self) -> usize {
        self.paths.len()
    }
}

/// Packages by name, and the names of those that somebody chose.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Packages(pub BTreeMap<String, Package>, pub BTreeSet<String>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Updated,
    Added,
    Removed,
    /// The same version, built with something new below it.
    Rebuilt,
}

/// What happens to one package.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub name: String,
    pub kind: Kind,
    pub before: String,
    pub after: String,
    /// How much more or less room it takes.
    pub growth: i64,
    /// Whether somebody chose it. Everything else came along as a part of something.
    pub is_chosen: bool,
}

/// All differences between two states.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Changes {
    pub list: Vec<Change>,
    /// Things without a version that differ, such as settings files.
    pub settings: usize,
    pub growth: i64,
}

impl Changes {
    pub fn count(&self, kind: Kind) -> usize {
        self.list.iter().filter(|change| change.kind == kind).count()
    }
}

/// Versions that only one side has. What both have only matters when nothing else is there to show.
fn joined(versions: &BTreeSet<String>, others: &BTreeSet<String>) -> String {
    let own: Vec<&str> = versions.difference(others).map(String::as_str).collect();
    if own.is_empty() {
        versions.iter().map(String::as_str).collect::<Vec<_>>().join(", ")
    } else {
        own.join(", ")
    }
}

impl Packages {
    pub fn changes_to(&self, after: &Self) -> Changes {
        let mut changes = Changes::default();
        let none = Package::default();
        let names: BTreeSet<&String> = self.0.keys().chain(after.0.keys()).collect();
        for name in names {
            let old = self.0.get(name).unwrap_or(&none);
            let new = after.0.get(name).unwrap_or(&none);
            let growth = new.size as i64 - old.size as i64;
            changes.growth += growth;
            if old.paths == new.paths {
                continue;
            }
            if old.versions.is_empty() && new.versions.is_empty() {
                changes.settings += 1;
                continue;
            }
            let kind = match (old.paths.is_empty(), new.paths.is_empty()) {
                (true, _) => Kind::Added,
                (_, true) => Kind::Removed,
                _ if old.versions == new.versions => Kind::Rebuilt,
                _ => Kind::Updated,
            };
            changes.list.push(Change {
                name: name.clone(),
                kind,
                before: joined(&old.versions, &new.versions),
                after: joined(&new.versions, &old.versions),
                growth,
                is_chosen: self.1.contains(name) || after.1.contains(name),
            });
        }
        changes.sort();
        changes
    }
}

impl Changes {
    /// What people know comes first, and what was only built again comes last.
    pub fn sort(&mut self) {
        self.list.sort_by_key(|change| {
            (change.kind == Kind::Rebuilt, !change.is_chosen, change.name.to_lowercase())
        });
    }
}

/// The differences between two states that are both in the store.
pub fn compare(before: &str, after: &str) -> Result<Changes> {
    let graph = Graph::of(&[before, after])?;
    if !graph.has(before) || !graph.has(after) {
        bail!("One of them is no longer there");
    }
    let packages = |root| graph.packages(&graph.below([root]));
    Ok(packages(before).changes_to(&packages(after)))
}

/// Why a package is a part of a system.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reason {
    /// The shortest way to it, without the system itself: `system-path`, `firefox`, `ffmpeg`. The first one is
    /// `system-path` for everything that stands in the configuration as a program.
    pub way: Vec<String>,
    /// The package with everything that it needs.
    pub size: u64,
    /// What goes away without it, as soon as no older generation needs it. `None` if nobody chose it, because then it
    /// only goes together with what needs it.
    pub freed: Option<u64>,
}

/// Finds out why a package is in a system, and what removing it brings. It is meant by the name of its entry in the
/// index and not by its attribute, because the store knows nothing else. `None` if it is not there.
pub fn reason(system: &str, package: &str) -> Result<Option<Reason>> {
    let system = target(system).with_context(|| format!("{system} does not lead into the store"))?;
    let graph = Graph::of(&[&system]).context("Nix does not know what belongs to it")?;
    Ok(graph.reason(&system, package))
}

/// Follows a link into the store.
pub fn target(link: impl AsRef<Path>) -> Option<String> {
    let path = fs::canonicalize(link).ok()?;
    path.starts_with(STORE).then(|| path.to_string_lossy().into_owned())
}

/// A small store for tests: each path with its size and what it needs.
#[cfg(test)]
pub fn sample(paths: &[(&str, u64, &[&str])]) -> Graph {
    let name = |name: &str| sample_path(name).replace(STORE, "");
    let line = |(own, size, needs): &(&str, u64, &[&str])| {
        let first = [name(own), size.to_string()].into_iter();
        first.chain(needs.iter().map(|other| name(other))).collect::<Vec<_>>().join("\t")
    };
    let lines: Vec<String> = paths.iter().map(line).collect();
    Graph::build(&Graph::recall(&lines.join("\n")))
}

#[cfg(test)]
pub fn sample_path(name: &str) -> String {
    format!("{STORE}{}-{name}", "a".repeat(32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_versions() {
        let hash = "00qyr7b83jxs7chgnazgzlncj36812jr";
        for (name, wanted) in [
            ("firefox-162.0.1", ("firefox", "162.0.1")),
            ("libselinux-3.10-bin", ("libselinux", "3.10")),
            ("linux-7.2.2-modules-shrunk", ("linux", "7.2.2")),
            ("noctalia-5.0.0-beta.10", ("noctalia", "5.0.0-beta.10")),
            ("foo-0-unstable-2026-01-02", ("foo", "0-unstable-2026-01-02")),
            ("glibc-locales-2.42-84", ("glibc-locales", "2.42-84")),
            ("unit-systemd-remount-fs.service", ("unit-systemd-remount-fs.service", "")),
            ("python3.13-requests-2.32.5", ("python3.13-requests", "2.32.5")),
            ("etc", ("etc", "")),
            ("btop-1.4.7.drv", ("btop", "1.4.7")),
            ("btop-1.4.8_fish-completions.drv", ("btop", "1.4.8")),
            ("bash-interactive-5.3p20-man", ("bash-interactive", "5.3p20")),
        ] {
            assert_eq!(split_name(&format!("{STORE}{hash}-{name}")), wanted, "{name}");
        }
        for (name, wanted) in [
            ("nghttp2-1.70.0", ""),
            ("nghttp2-1.70.0-lib", "lib"),
            ("linux-7.2.2-modules-shrunk", "modules-shrunk"),
            ("getconf-bin", "bin"),
            ("btop-1.4.8_fish-completions.drv", "fish-completions"),
        ] {
            assert_eq!(output(&format!("{STORE}{hash}-{name}")), wanted, "{name}");
        }
    }

    fn graph() -> Graph {
        let path = |letter: &str, name: &str| format!("{STORE}{}-{name}", letter.repeat(32));
        let info = |size: u64, needs: &[String]| serde_json::json!({ "narSize": size, "references": needs });
        let (glibc, old, new) = (path("a", "glibc-2.42"), path("b", "fd-1.0"), path("c", "fd-2.0"));
        let (sw1, sw2) = (path("d", "system-path"), path("e", "system-path"));
        let extra = path("f", "helix-25.07");
        let said = serde_json::json!({
            &glibc: info(100, &[]),
            &old: info(10, &[glibc.clone(), old.clone()]),
            &new: info(15, std::slice::from_ref(&glibc)),
            &extra: info(40, std::slice::from_ref(&glibc)),
            &sw1: info(1, std::slice::from_ref(&old)),
            &sw2: info(1, &[new.clone(), extra.clone()]),
            path("g", "gone-1.0"): null,
        });
        // By way of the file, which must not lose anything.
        Graph::build(&Graph::recall(&Graph::write_down(&Graph::parse(&said.to_string()).unwrap())))
    }

    #[test]
    fn sizes_and_sharing() {
        let graph = graph();
        let root = |letter: &str| format!("{STORE}{}-system-path", letter.repeat(32));
        let (first, second) = (graph.below([root("d").as_str()]), graph.below([root("e").as_str()]));
        assert_eq!((graph.size(&first), graph.size(&second)), (111, 156));
        assert_eq!(graph.size(&first.without(&second)), 11);
        let mut both = first.clone();
        both.join(&second);
        assert_eq!((both.nodes().count(), graph.size(&both)), (graph.count(), graph.total()));
    }

    #[test]
    fn differences() {
        let graph = graph();
        let packages = |letter: &str| {
            graph.packages(&graph.below([format!("{STORE}{}-system-path", letter.repeat(32)).as_str()]))
        };
        let changes = packages("d").changes_to(&packages("e"));
        assert_eq!(changes.growth, 45);
        assert_eq!(changes.settings, 1);
        let list: Vec<_> = changes.list.iter().map(|c| (c.name.as_str(), c.kind, c.is_chosen)).collect();
        assert_eq!(list, [("fd", Kind::Updated, true), ("helix", Kind::Added, true)]);
        assert_eq!((changes.list[0].before.as_str(), changes.list[0].after.as_str()), ("1.0", "2.0"));
    }

    #[test]
    fn choices_that_need_something() {
        let graph = sample(&[
            ("nixos-system-x-1", 1, &["system-path", "unit-x.service"]),
            ("system-path", 1, &["mpv-1.0", "gimp-3.0", "gtk-4.1"]),
            ("mpv-1.0", 1, &["ffmpeg-8.0", "gtk-4.1"]),
            ("gimp-3.0", 1, &["gtk-4.0"]),
            ("ffmpeg-8.0", 1, &["glibc-2.0"]),
            ("gtk-4.0", 1, &["glibc-2.0"]),
            ("gtk-4.1", 1, &["glibc-2.0"]),
            ("glibc-2.0", 1, &[]),
            ("unit-x.service", 1, &["tool-1.0"]),
            ("tool-1.0", 1, &[]),
        ]);
        let above = Above::new(&graph, &graph.all());
        let choices = |name: &str| above.choices(&[sample_path(name)]).join(" ");
        assert_eq!((choices("gtk-4.0"), choices("gtk-4.1")), ("gimp".into(), "gtk mpv".into()));
        assert_eq!(choices("ffmpeg-8.0"), "mpv");
        // The nearest first, and everybody once.
        assert_eq!(choices("glibc-2.0"), "gtk mpv gimp");
        assert_eq!((choices("tool-1.0"), choices("none")), (String::new(), String::new()));
    }

    #[test]
    fn why_something_is_there() {
        let needs = [
            ("nixos-system-x-1", 1, vec!["etc", "system-path"]),
            ("etc", 2, vec!["unit-x.service"]),
            ("unit-x.service", 4, vec!["mpv-1.0", "tool-1.0"]),
            ("system-path", 8, vec!["mpv-1.0", "mpv-1.0-man", "firefox-1.0", "tool-1.0"]),
            ("firefox-1.0", 16, vec!["ffmpeg-1.0"]),
            ("mpv-1.0", 32, vec!["ffmpeg-1.0"]),
            ("mpv-1.0-man", 64, vec![]),
            ("ffmpeg-1.0", 128, vec!["glibc-1.0"]),
            ("tool-1.0", 256, vec!["own-1.0"]),
            ("own-1.0", 512, vec![]),
            ("glibc-1.0", 1024, vec![]),
        ];
        let ask = |without: &str, package: &str| {
            let needs = needs.each_ref().map(|(name, size, needs)| {
                (*name, *size, if *name == without { &[][..] } else { needs.as_slice() })
            });
            sample(&needs).reason(&sample_path("nixos-system-x-1"), package)
        };
        let reason = |way: &[&str], size, freed| {
            Some(Reason { way: way.iter().map(|name| name.to_string()).collect(), size, freed })
        };
        let all = "";
        // A service needs it as well, so only the manual goes away.
        assert_eq!(ask(all, "mpv"), reason(&["system-path", "mpv"], 32 + 64 + 128 + 1024, Some(64)));
        assert_eq!(ask("etc", "mpv"), reason(&["system-path", "mpv"], 32 + 64 + 128 + 1024, Some(32 + 64)));
        assert_eq!(ask("etc", "tool"), reason(&["system-path", "tool"], 256 + 512, Some(256 + 512)));
        assert_eq!(ask("etc", "own"), reason(&["system-path", "tool", "own"], 512, None));
        assert_eq!(
            ask("system-path", "mpv"),
            reason(&["etc", "unit-x.service", "mpv"], 32 + 128 + 1024, None)
        );
        assert_eq!(ask(all, "nothing"), None);
    }
}
