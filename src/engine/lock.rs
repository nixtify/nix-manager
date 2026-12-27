//! The lock file of a flake: which sources a system is made of, and how old they are.

use std::{collections::BTreeMap, fs, io::ErrorKind, path::Path};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::Value;

use super::{
    explain::{ASK_FOR_HELP, Problem},
    generations, known, place,
};

/// Sources that belong together, as the module for NixOS writes them down.
const GROUPS: &str = "etc/nix-manager/source-groups.json";

/// Sources that somebody wants to update together, by the name of the group.
pub fn groups() -> BTreeMap<String, Vec<String>> {
    place::recall(&Path::new(generations::RUNNING).join(GROUPS)).unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Input {
    pub name: String,
    pub revision: String,
    /// When the source was last changed, in seconds since 1970.
    pub modified: i64,
    pub origin: Origin,
}

/// Where new versions of a source come from.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Origin {
    Forge {
        kind: String,
        owner: String,
        repo: String,
        branch: Option<String>,
        host: Option<String>,
    },
    Git {
        url: String,
        branch: Option<String>,
    },
    /// Fixed on purpose, or something that has no newer versions to ask for.
    #[default]
    Fixed,
}

#[derive(Deserialize)]
struct Lock {
    nodes: BTreeMap<String, Node>,
    root: String,
}

#[derive(Default, Deserialize)]
struct Node {
    #[serde(default)]
    inputs: BTreeMap<String, Edge>,
    #[serde(default)]
    locked: Value,
    #[serde(default)]
    original: Value,
}

#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum Edge {
    Node(String),
    /// "Use the same one as over there", as a path that starts at the root.
    Follows(serde::de::IgnoredAny),
}

impl Origin {
    fn read(original: &Value) -> Self {
        let text = |key: &str| original.get(key).and_then(Value::as_str).map(str::to_string);
        if text("rev").is_some() {
            return Self::Fixed;
        }
        match (text("type").as_deref(), text("owner"), text("repo"), text("url")) {
            (Some(kind @ ("github" | "gitlab" | "sourcehut")), Some(owner), Some(repo), _) => {
                Self::Forge { kind: kind.into(), owner, repo, branch: text("ref"), host: text("host") }
            }
            (Some("git"), _, _, Some(url)) if !url.starts_with("file:") && url.contains(':') => {
                Self::Git { url, branch: text("ref") }
            }
            _ => Self::Fixed,
        }
    }

    /// Reads what people write, such as `github:NixOS/nixpkgs/nixos-unstable`. A channel is a branch with another
    /// address.
    pub fn from_url(url: &str) -> Self {
        let channel = ["https://channels.nixos.org/", "https://nixos.org/channels/"]
            .iter()
            .find_map(|start| url.strip_prefix(start)?.strip_suffix("/nixexprs.tar.xz"));
        if let Some(channel) = channel.filter(|channel| !channel.contains('/')) {
            return Self::from_url(&format!("github:NixOS/nixpkgs/{channel}"));
        }
        let Some(path) = url.strip_prefix("github:") else { return Self::Fixed };
        let mut parts = path.split(['?', '#']).next().unwrap_or(path).splitn(3, '/');
        let (Some(owner), Some(repo)) = (parts.next(), parts.next()) else { return Self::Fixed };
        let branch = parts.next().map(str::to_string);
        if branch.as_deref().is_some_and(is_revision) || path.contains("rev=") {
            return Self::Fixed;
        }
        Self::Forge { kind: "github".into(), owner: owner.into(), repo: repo.into(), branch, host: None }
    }

    /// The address for Git, and the branch to ask for.
    pub fn remote(&self) -> Option<(String, Option<&str>)> {
        match self {
            Self::Forge { kind, owner, repo, branch, host } => {
                let usual = match kind.as_str() {
                    "github" => "github.com",
                    "gitlab" => "gitlab.com",
                    _ => "git.sr.ht",
                };
                let host = host.as_deref().unwrap_or(usual);
                Some((format!("https://{host}/{}/{repo}", owner.replace("%2F", "/")), branch.as_deref()))
            }
            Self::Git { url, branch } => Some((url.trim_start_matches("git+").into(), branch.as_deref())),
            Self::Fixed => None,
        }
    }

    /// The same source at exactly one revision, as Nix wants to hear it.
    pub fn at(&self, revision: &str) -> Option<String> {
        match self {
            Self::Forge { kind, owner, repo, host, .. } => {
                let host = host.as_ref().map(|host| format!("?host={host}")).unwrap_or_default();
                Some(format!("{kind}:{owner}/{repo}/{revision}{host}"))
            }
            Self::Git { url, branch } => {
                let start = if url.starts_with("git+") { "" } else { "git+" };
                let join = if url.contains('?') { '&' } else { '?' };
                let branch = branch.as_ref().map(|branch| format!("ref={branch}&")).unwrap_or_default();
                Some(format!("{start}{url}{join}{branch}rev={revision}"))
            }
            Self::Fixed => None,
        }
    }

    /// A page that shows what changed between two revisions.
    pub fn compare_page(&self, old: &str, new: &str) -> Option<String> {
        self.github().map(|(owner, repo)| format!("https://github.com/{owner}/{repo}/compare/{old}...{new}"))
    }

    /// Owner and name of something on GitHub, however its address is written.
    pub fn github(&self) -> Option<(&str, &str)> {
        let (owner, repo) = match self {
            Self::Forge { kind, owner, repo, host: None, .. } if kind == "github" => (&**owner, &**repo),
            Self::Git { url, .. } => {
                let path = url.trim_start_matches("git+").strip_prefix("https://github.com/")?;
                path.trim_end_matches('/').trim_end_matches(".git").split_once('/')?
            }
            _ => return None,
        };
        // Both become a part of an address.
        let is_name = |text: &str| {
            !text.is_empty()
                && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
        };
        (is_name(owner) && is_name(repo)).then_some((owner, repo))
    }

    pub fn branch(&self) -> Option<&str> {
        match self {
            Self::Forge { branch, .. } | Self::Git { branch, .. } => branch.as_deref(),
            Self::Fixed => None,
        }
    }

    pub fn is_nixpkgs(&self) -> bool {
        matches!(self, Self::Forge { owner, repo, .. }
            if owner.eq_ignore_ascii_case("nixos") && repo.eq_ignore_ascii_case("nixpkgs"))
    }
}

pub fn is_revision(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn read(path: &Path) -> Result<Vec<Input>, Problem> {
    let text = fs::read_to_string(path).map_err(|error| match error.kind() {
        ErrorKind::NotFound => Problem::new("There is no flake.lock yet", "Rebuild once, and it is there.")
            .because("It says which version of every source is in use, and comes with the first build."),
        ErrorKind::PermissionDenied => {
            Problem::new("flake.lock cannot be read", "Give the file to your own user, then try again.")
                .because("Your user may not read it, so nobody knows which sources there are.")
        }
        _ => Problem::new("flake.lock cannot be read", ASK_FOR_HELP)
            .because(known::sentence(&error.to_string())),
    })?;
    parse(&text).map_err(|error| {
        if text.contains("\n<<<<<<< ") {
            return Problem::new(
                "flake.lock has a conflict",
                "Take one of them with “git checkout --ours flake.lock”.",
            )
            .because("Git could not bring two versions of it together.");
        }
        Problem::new("flake.lock has a mistake", "Take the last good one with “git checkout flake.lock”.")
            .because(format!("Nobody knows which sources there are. {}", known::sentence(&error.to_string())))
    })
}

/// The sources that the flake itself names, without those that only follow another one.
pub fn parse(text: &str) -> Result<Vec<Input>> {
    let lock: Lock = serde_json::from_str(text)?;
    let root = lock.nodes.get(&lock.root).context("It has no root")?;
    let mut inputs = Vec::new();
    for (name, edge) in &root.inputs {
        let Edge::Node(node) = edge else { continue };
        let Some(node) = lock.nodes.get(node) else { bail!("{name} is missing") };
        inputs.push(Input {
            name: name.clone(),
            revision: node.locked.get("rev").and_then(Value::as_str).unwrap_or_default().into(),
            modified: node.locked.get("lastModified").and_then(Value::as_i64).unwrap_or_default(),
            origin: Origin::read(&node.original),
        });
    }
    Ok(inputs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::Scratch;

    const LOCK: &str = r#"{ "nodes": {
        "root": { "inputs": { "nixpkgs": "nixpkgs_2", "tool": "tool", "same": ["tool", "nixpkgs"], "pinned": "pinned" } },
        "nixpkgs_2": { "locked": { "rev": "aaa", "lastModified": 5 },
            "original": { "type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-unstable" } },
        "tool": { "inputs": { "nixpkgs": ["nixpkgs"] }, "locked": { "rev": "bbb" },
            "original": { "type": "git", "url": "https://example.org/tool.git" } },
        "pinned": { "locked": { "rev": "ccc" },
            "original": { "type": "github", "owner": "a", "repo": "b", "rev": "ccc" } }
    }, "root": "root", "version": 7 }"#;

    #[test]
    fn a_file_that_cannot_be_read_has_a_reason() {
        let scratch = Scratch::new("lock");
        let path = scratch.0.join("flake.lock");
        assert_eq!(read(&path).unwrap_err().title, "There is no flake.lock yet");
        fs::write(&path, "{\n<<<<<<< HEAD\n").unwrap();
        assert_eq!(read(&path).unwrap_err().title, "flake.lock has a conflict");
        fs::write(&path, "{ \"nodes\": 5 }").unwrap();
        assert_eq!(read(&path).unwrap_err().title, "flake.lock has a mistake");
        fs::write(&path, LOCK).unwrap();
        assert!(read(&path).is_ok());
    }

    #[test]
    fn sources_of_a_flake() {
        let inputs = parse(LOCK).unwrap();
        let names: Vec<&str> = inputs.iter().map(|input| input.name.as_str()).collect();
        assert_eq!(names, ["nixpkgs", "pinned", "tool"]);
        assert_eq!((inputs[0].revision.as_str(), inputs[0].modified), ("aaa", 5));
        assert!(inputs[0].origin.is_nixpkgs());
        assert_eq!(inputs[1].origin, Origin::Fixed);
        assert_eq!(inputs[2].origin.at("ddd").unwrap(), "git+https://example.org/tool.git?rev=ddd");
        assert_eq!(inputs[0].origin.at("ddd").unwrap(), "github:NixOS/nixpkgs/ddd");
        let (url, branch) = inputs[0].origin.remote().unwrap();
        assert_eq!((url.as_str(), branch), ("https://github.com/NixOS/nixpkgs", Some("nixos-unstable")));
    }

    #[test]
    fn written_addresses() {
        assert_eq!(Origin::from_url("github:a/b").remote().unwrap().0, "https://github.com/a/b");
        assert_eq!(Origin::from_url("github:a/b/main#x").branch(), Some("main"));
        assert_eq!(Origin::from_url(&format!("github:a/b/{}", "0".repeat(40))), Origin::Fixed);
        assert_eq!(Origin::from_url("path:/x"), Origin::Fixed);
        assert_eq!(Origin::from_url("github:a/b/main").github(), Some(("a", "b")));
        let git = |url: &str| Origin::Git { url: url.into(), branch: None };
        assert_eq!(git("git+https://github.com/a/b.git").github(), Some(("a", "b")));
        assert_eq!(git("https://github.com/a/b/c?d").github(), None);
        assert_eq!(git("https://example.org/a/b").github(), None);
        let channel = Origin::from_url("https://channels.nixos.org/nixos-unstable/nixexprs.tar.xz");
        assert!(channel.is_nixpkgs() && channel.branch() == Some("nixos-unstable"));
    }
}
