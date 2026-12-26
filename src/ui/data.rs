//! What the pages show. All of it is read on another thread and then put in place at once.

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    config::Settings,
    engine::{
        check::{Check, State},
        explain::Problem,
        facts::Health,
        generations::{self, Generation},
        index,
        lists::Home,
        lock::{self, Input},
        place::{self, Place},
        prepare::Prepared,
        preview,
        profiles::{self, Entry, LastChange},
        pull::Remote,
        storage::{self, Disk},
        store::Packages,
        switches::{self, Catalog, Value, Values},
        usage::{Store, Usage},
    },
};

#[derive(Clone, Default)]
pub struct Data {
    pub is_loaded: bool,
    pub place: Option<Place>,
    pub generations: Vec<Generation>,
    pub inputs: Vec<Input>,
    /// How many seconds Nix needed the last time to work out what an update brings.
    pub exact_took: Option<u64>,
    /// Why nobody knows which sources there are.
    pub lock_problem: Option<Problem>,
    pub check: Check,
    /// Sources by name that nobody wants to hear about.
    pub ignored: Vec<String>,
    pub catalog: Option<Catalog>,
    /// What the file with the switches says.
    pub switches: Values,
    /// The lists of programs in the configuration.
    pub home: Home,
    pub remote: Option<Remote>,
    pub disk: Option<Disk>,
    pub usage: Usage,
    pub programs: Vec<Entry>,
    pub program_news: BTreeMap<String, Option<String>>,
    pub last_change: Option<LastChange>,
    pub prepared: Option<Prepared>,
    /// Whether the configuration is still the one that `prepared` was built from.
    pub is_current: bool,
    pub needs_restart: bool,
    pub unknown_files: Vec<String>,
    pub health: Health,
}

impl Data {
    /// Everything that can be read in a moment, and nothing from the network.
    pub fn load(settings: &Settings) -> Self {
        let place = Place::find(&settings.configuration.folder, &settings.configuration.host);
        let (inputs, lock_problem) = match place.as_ref().map(|place| lock::read(&place.lock())) {
            Some(Ok(inputs)) => (inputs, None),
            Some(Err(problem)) => (Vec::new(), Some(problem)),
            None => (Vec::new(), None),
        };
        let check = Check::recall();
        let programs = profiles::read();
        let prepared = Prepared::recall();
        let of_git = place.as_ref().filter(|place| place.is_git());
        Self {
            is_loaded: true,
            exact_took: preview::exact_took(),
            ignored: settings.updates.ignored.clone(),
            health: Health::read(),
            generations: generations::system(),
            catalog: Catalog::read(),
            switches: place.as_ref().and_then(|place| switches::read(place).ok()).unwrap_or_default(),
            home: place.as_ref().map(Home::find).unwrap_or_default(),
            remote: of_git.and_then(Remote::read),
            unknown_files: of_git.map(Place::unknown_files).unwrap_or_default(),
            disk: storage::disk(),
            usage: place::recall(&place::cache("usage.json")).unwrap_or_default(),
            program_news: profiles::news(&programs, &check),
            last_change: profiles::last_change(),
            is_current: prepared.as_ref().is_some_and(Prepared::is_current),
            needs_restart: generations::needs_restart(generations::RUNNING),
            prepared,
            programs,
            inputs,
            lock_problem,
            check,
            place,
        }
    }

    /// The new system that waits to be switched on. One that is the same as the running system is none.
    pub fn waiting(&self) -> Option<&Prepared> {
        self.prepared.as_ref().filter(|prepared| !prepared.is_same)
    }

    pub fn running(&self) -> Option<&Generation> {
        self.generations.iter().find(|one| one.is_running)
    }

    pub fn state(&self, input: &Input) -> State {
        self.check.state(&input.origin, &input.revision)
    }

    /// Sources with something new, each with its new revision.
    pub fn news(&self) -> Vec<(String, String)> {
        let mut news = self.check.news(&self.inputs);
        news.retain(|(name, _)| !self.ignored.contains(name));
        news
    }

    /// How the sources stand, in a few words. Without a lock file nobody knows that.
    pub fn about_sources(&self) -> String {
        match &self.lock_problem {
            Some(problem) => problem.title.clone(),
            None => self.check.summary(self.watched()).title(),
        }
    }

    /// The sources that are asked for something new.
    pub fn watched(&self) -> impl Iterator<Item = &Input> {
        self.inputs.iter().filter(|input| !self.ignored.contains(&input.name))
    }

    /// The lists of packages that are worth having: one for the system and one for the programs.
    pub fn channels(&self, source: &str) -> Vec<String> {
        let programs = lock::Origin::from_url(source);
        let origins = self.watched().map(|input| &input.origin).chain([&programs]);
        let mut channels: Vec<String> = origins
            .filter(|origin| origin.is_nixpkgs())
            .filter_map(|origin| origin.branch().filter(|branch| index::is_channel(branch)))
            .map(str::to_string)
            .collect();
        channels.sort();
        channels.dedup();
        channels
    }

    /// The list of packages for the system. Without one, that of new programs.
    pub fn channel(&self, source: &str) -> String {
        let programs = lock::Origin::from_url(source);
        // There can be several releases of Nixpkgs, and nearly everybody calls the main one that.
        let main = self.inputs.iter().filter(|input| input.name == "nixpkgs");
        let origins = main.chain(&self.inputs).map(|input| &input.origin).chain([&programs]);
        let mut channels = origins.filter(|origin| origin.is_nixpkgs()).filter_map(|origin| origin.branch());
        channels.find(|branch| index::is_channel(branch)).unwrap_or("nixos-unstable").to_string()
    }

    /// Switches in the file that the running system does not have yet.
    pub fn pending(&self) -> impl Iterator<Item = &String> {
        let is_other = |key: &str, value: &Value| {
            let now = self.catalog.as_ref().and_then(|catalog| catalog.current.get(key));
            now.is_some_and(|now| now != value)
        };
        self.switches.iter().filter(move |(key, value)| is_other(key, value)).map(|(key, _)| key)
    }
}

/// Parts that take longer to find out, and stay valid while the system is the same.
#[derive(Default)]
pub struct Slow {
    pub installed: Option<Arc<Packages>>,
    pub store: Option<Arc<Store>>,
}
