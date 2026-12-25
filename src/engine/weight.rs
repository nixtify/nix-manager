//! What a program would download, as Nix works it out for this configuration. That takes seconds, so it is asked for in
//! the background and kept for as long as the configuration has the same sources.

use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::{
    live::Live,
    nixlog::{self, Reader},
    place::{self, Place},
    prepare, store,
};
use crate::util::Cancel;

/// The recipe, and the parts of the package that come into the system.
const QUESTION: &str = r#"package: [ package.drvPath (package.meta.outputsToInstall or [ "out" ]) ]"#;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Weight {
    /// The version that these sources have. The index knows only the newest one.
    pub version: String,
    /// Bytes that are not here yet, packed and unpacked.
    pub download: u64,
    pub unpacked: u64,
    /// How many packages arrive, with everything that the program needs.
    pub fetches: usize,
    /// How many no server has, so that this computer builds them.
    pub builds: usize,
}

#[derive(Clone, Serialize, Deserialize)]
struct Known {
    recipe: String,
    outputs: Vec<String>,
    weight: Weight,
}

/// Everything that was asked for with the same lock file.
#[derive(Default, Serialize, Deserialize)]
struct Answers {
    lock: String,
    programs: BTreeMap<String, Known>,
}

fn file() -> PathBuf {
    place::cache("weights.json")
}

impl Answers {
    fn recall(place: &Place) -> Self {
        let mut hasher = DefaultHasher::new();
        (fs::read(place.lock()).unwrap_or_default(), &place.host).hash(&mut hasher);
        let lock = format!("{:016x}", hasher.finish());
        let known: Option<Self> = place::recall(&file());
        known.filter(|known| known.lock == lock).unwrap_or(Self { lock, ..Self::default() })
    }
}

impl Weight {
    /// The last answer, if it still fits.
    pub fn recall(place: &Place, attribute: &str) -> Option<Self> {
        Answers::recall(place).programs.remove(attribute).map(|known| known.weight)
    }

    /// Asks Nix about a package of the index. The second time is quick, and sees what has arrived since. Only one of
    /// these should run at a time, and `cancel` stops it.
    pub fn ask(place: &Place, attribute: &str, is_free: bool, cancel: &Cancel) -> Result<Self> {
        let known = Answers::recall(place).programs.remove(attribute);
        let known = known.filter(|known| Path::new(&known.recipe).exists());
        let mut known = match known {
            Some(known) => known,
            None => look_up(place, attribute, is_free, cancel)?,
        };
        let target = format!("{}^{}", known.recipe, known.outputs.join(","));
        let plan = prepare::dry_run(&target, &Live::default(), cancel, false)?;
        known.weight = Self {
            version: store::split_name(&known.recipe).1.into(),
            download: plan.download,
            unpacked: plan.unpacked,
            fetches: plan.fetches.len(),
            builds: plan.builds.len(),
        };
        let weight = known.weight.clone();
        let mut answers = Answers::recall(place);
        answers.programs.insert(attribute.into(), known);
        place::remember(&file(), &answers)?;
        Ok(weight)
    }
}

/// Finds the recipe in the packages of the system itself, so that its own changes to them count as well.
fn look_up(place: &Place, attribute: &str, is_free: bool, cancel: &Cancel) -> Result<Known> {
    let mut command = place.nix(&["eval", "--json", "--no-write-lock-file", "--apply", QUESTION]);
    if !is_free {
        // Only to look at it. Whether it may be installed is a question for later.
        command.env("NIXPKGS_ALLOW_UNFREE", "1").arg("--impure");
    }
    command.arg(format!(".#nixosConfigurations.\"{}\".pkgs.{attribute}", place.host));
    let text = nixlog::follow(command, cancel, &mut Reader::new(&Live::default()).without_tiles())?;
    let (recipe, outputs) = serde_json::from_str(&text).context("Nix did not say how to build it")?;
    Ok(Known { recipe, outputs, weight: Weight::default() })
}
