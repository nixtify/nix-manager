//! Why a version of a package is still there, in a few words.

use super::listed;
use crate::{
    engine::usage::{Need, Part},
    paths,
};

/// So many names fit beside a version, with how many more there are.
const FITTING: usize = 2;

/// What fits into a row, and everybody who needs it for whoever points at that. `package` is what the version belongs to.
pub fn why(package: &str, part: Part, need: &Need) -> (String, Vec<String>) {
    match need {
        Need::Nobody => ("nothing needs it".into(), Vec::new()),
        Need::Chosen(names) if names.is_empty() => (
            if part == Part::Programs { "for your programs" } else { "for the system itself" }.into(),
            Vec::new(),
        ),
        // It is not there for anybody else.
        Need::Chosen(names) if names[0] == package => ("installed".into(), Vec::new()),
        Need::Chosen(names) => (format!("for {}", listed(names, FITTING)), names.clone()),
        Need::Generations(numbers) => {
            let names: Vec<String> = numbers.iter().map(ToString::to_string).collect();
            let word = if names.len() == 1 { "generation" } else { "generations" };
            (format!("{word} {}", listed(&names, FITTING)), names)
        }
        Need::Others(places, is_running) => {
            let running = is_running.then(|| "programs that run".to_string());
            let names: Vec<String> =
                places.iter().map(|place| paths::display(place)).chain(running).collect();
            (format!("for {}", listed(&names, FITTING)), names)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_fit_into_a_row() {
        let said = |need: Need| why("gtk", Part::System, &need).0;
        let names = |names: &[&str]| Need::Chosen(names.iter().map(ToString::to_string).collect());
        assert_eq!(said(names(&["firefox", "mpv", "gimp", "helix"])), "for firefox, mpv and 2 more");
        assert_eq!(said(names(&["gtk", "mpv"])), "installed");
        assert_eq!(said(names(&[])), "for the system itself");
        assert_eq!(said(Need::Generations(vec![3])), "generation 3");
        assert_eq!(said(Need::Generations(vec![3, 2])), "generations 3, 2");
        assert_eq!(
            said(Need::Others(vec!["/srv/a/result".into()], true)),
            "for /srv/a/result, programs that run"
        );
        assert_eq!(said(Need::Nobody), "nothing needs it");
    }
}
