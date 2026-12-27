//! Which packages NixOS can set up with a module, such as `steam` with `programs.steam`. The list of options that is
//! published next to the list of packages knows that.

use std::{collections::HashMap, io::Read};

use anyhow::{Context, Result};
use serde::Deserialize;

/// Where a module has the same name as its package.
const NAMESAKES: [&str; 4] = ["programs", "services", "virtualisation", "hardware"];

/// Programs that are not complete without their module, because it gives them rights, rules for devices or an open port.
/// All of them are switched on by `programs.<name>.enable`.
const NEEDED: [&str; 32] = [
    "ausweisapp",
    "bandwhich",
    "bazecor",
    "chrysalis",
    "droidcam",
    "firejail",
    "flashrom",
    "gamemode",
    "gphoto2",
    "gpu-screen-recorder",
    "iftop",
    "iotop",
    "k3b",
    "localsend",
    "minipro",
    "mtr",
    "nexttrace",
    "noisetorch",
    "projecteur",
    "qdmr",
    "rpcs3",
    "sniffnet",
    "solaar",
    "steam",
    "streamdeck-ui",
    "tcpdump",
    "traceroute",
    "trippy",
    "wavemon",
    "weylus",
    "wireshark",
    "ydotool",
];

/// Whether a package does only half of its work on its own.
pub fn is_needed(package: &str) -> bool {
    NEEDED.contains(&package)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Choice {
    default: Option<Written>,
}

/// A value as it is written in Nix.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Written {
    text: String,
}

/// Reads all options of NixOS and tells the module for each package that has one.
pub fn read(options: impl Read) -> Result<HashMap<String, String>> {
    let options: HashMap<String, Choice> =
        serde_json::from_reader(options).context("The list of options looks different than expected")?;
    let mut found: HashMap<&str, (bool, usize, &str)> = HashMap::new();
    for module in options.keys().filter_map(|name| name.strip_suffix(".enable")) {
        // "services.x.instances.<name>" is a part of a module, and nobody can write it down like that.
        if module.contains('<') {
            continue;
        }
        let namesake = module.split_once('.').filter(|(start, _)| NAMESAKES.contains(start));
        let default = options.get(&format!("{module}.package")).and_then(|option| option.default.as_ref());
        let default = default.and_then(|written| written.text.trim().strip_prefix("pkgs."));
        for (package, is_other) in [(namesake.map(|(_, name)| name), false), (default, true)] {
            // The same name counts most, then the module that is not a part of another one.
            let rank = (is_other, module.matches('.').count(), module);
            if let Some(package) = package {
                found.entry(package).and_modify(|best| *best = rank.min(*best)).or_insert(rank);
            }
        }
    }
    Ok(found.into_iter().map(|(package, (_, _, module))| (package.into(), module.into())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_module_for_a_package() {
        let option = |name: &str, default: &str| {
            format!(
                r#""{name}": {{ "type": "x", "default": {{ "_type": "literalExpression", "text": "{default}" }} }}"#
            )
        };
        let options = [
            option("programs.steam.enable", "false"),
            option("programs.steam.package", "pkgs.steam"),
            option("services.wivrn.steam.enable", "false"),
            option("services.wivrn.steam.package", "pkgs.steam"),
            option("programs.kdeconnect.enable", "false"),
            option("programs.kdeconnect.package", "pkgs.kdePackages.kdeconnect-kde"),
            option("services.vault-agent.instances.<name>.enable", "false"),
            option("services.vault-agent.instances.<name>.package", "pkgs.vault"),
            option("services.atuin.enable", "false"),
            option("programs.atuin.enable", "false"),
            r#""programs.nothing.package": {}"#.into(),
        ];
        let found = read(format!("{{{}}}", options.join(",")).as_bytes()).unwrap();
        let module = |package: &str| found.get(package).map(String::as_str);
        assert_eq!(module("steam"), Some("programs.steam"));
        assert_eq!(module("kdePackages.kdeconnect-kde"), Some("programs.kdeconnect"));
        assert_eq!(module("atuin"), Some("programs.atuin"));
        assert_eq!((module("vault"), module("nothing")), (None, None));
    }
}
