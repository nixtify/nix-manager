//! What there is to say about a program and about its line in a list.

use super::words;
use crate::engine::{
    details::Details,
    lists::{Form, Line, List, Release},
    store::Reason,
    weight::Weight,
};

/// Nobody reads more than this at once.
const LONGEST: usize = 1500;
/// How the choice of a module is called among the releases.
const MODULE: &str = "module";

/// Something to choose: its name, how it is called for people, and more about it.
pub type Choosable = (String, String, String);

/// The licence, and whether that is a free one if its name does not say so.
pub fn licence(details: &Details, is_free: bool) -> String {
    let licence = &details.licence;
    let is_clear = is_free || licence.to_lowercase().starts_with("unfree");
    if is_clear { licence.clone() } else { format!("{licence}, not free") }
}

/// How much something needs that is here.
pub fn takes(reason: &Reason) -> String {
    let size = words::size(reason.size);
    match reason.freed {
        Some(freed) => format!("{size}, removing it frees {}", words::size(freed)),
        None => size,
    }
}

/// What comes with something that is not here.
pub fn brings(weight: &Weight) -> String {
    let mut parts = Vec::new();
    if weight.download > 0 {
        parts.push(format!("{} to download", words::size(weight.download)));
        parts.push(format!("{} on the disk", words::size(weight.unpacked)));
    }
    if weight.builds > 0 {
        parts.push(format!("{} to build here", words::count(weight.builds, "package")));
    }
    if parts.is_empty() { "nothing to download, it is on the disk".into() } else { parts.join(", ") }
}

/// What has brought something that nobody has chosen.
pub fn why(reason: &Reason) -> String {
    let way = reason.way.iter().map(String::as_str).filter(|part| *part != "system-path");
    match way.collect::<Vec<_>>().as_slice() {
        [] => String::new(),
        [_] => "your system, it is in the configuration".into(),
        [above @ .., _] => above.join(" › "),
    }
}

/// The whole description, and who takes care of the package.
pub fn prose(details: &Details) -> String {
    let people = details.maintainers.iter().map(|name| format!("@{name}"));
    let people = people.chain(details.teams.iter().map(|name| format!("team {name}")));
    let people = people.collect::<Vec<_>>().join(", ");
    let people = if people.is_empty() { people } else { format!("Kept by {people}") };
    let parts = [plain(&details.description), people];
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// Descriptions have line breaks and marks as in Markdown. Only paragraphs and lists are kept of that.
fn plain(text: &str) -> String {
    let mut prose = String::new();
    for line in text.lines().map(str::trim) {
        let item = line.strip_prefix("- ").or(line.strip_prefix("* "));
        match (item, prose.is_empty() || prose.ends_with('\n')) {
            _ if line.is_empty() => {
                if !prose.is_empty() && !prose.ends_with("\n\n") {
                    prose.push_str(if prose.ends_with('\n') { "\n" } else { "\n\n" });
                }
                continue;
            }
            (Some(_), false) => prose.push('\n'),
            (None, false) => prose.push(' '),
            _ => {}
        }
        if item.is_some() {
            prose.push_str("· ");
        }
        prose.push_str(&item.unwrap_or(line).replace(['`', '*'], ""));
    }
    let end = prose.trim_end().len();
    prose.truncate(end);
    if let Some((end, _)) = prose.char_indices().nth(LONGEST) {
        prose.truncate(end);
        prose.push('…');
    }
    prose
}

/// The lists as somebody thinks of them: that of this computer, and those that others read as well.
pub fn computers(files: &[List]) -> Vec<Choosable> {
    let is_only = |list: &List| files.iter().filter(|other| other.is_own == list.is_own).count() == 1;
    let text = |list: &List| match list.is_own {
        true if is_only(list) => "This one".to_string(),
        false if is_only(list) => "All".into(),
        _ => list.name.clone(),
    };
    files.iter().rev().map(|list| (list.name.clone(), text(list), list.name.clone())).collect()
}

pub fn form_name(form: &Form) -> &'static str {
    match form {
        Form::Package(release) => release.map(Release::name).unwrap_or_default(),
        Form::Module => MODULE,
    }
}

/// Everything that a program can come from. What is written down already is always one of them.
pub fn forms(releases: &[Release], has_module: bool, now: &Form) -> Vec<Choosable> {
    let option = |name: &str, text: &str, hint: &str| (name.to_string(), text.to_string(), hint.to_string());
    let mut forms = vec![option("", "Your release", "The same version of Nixpkgs as your system")];
    let is_known = |release: &Release| releases.contains(release) || *now == Form::Package(Some(*release));
    forms.extend(Release::ALL.into_iter().filter(is_known).map(|release| match release {
        Release::Stable => option(release.name(), "Stable", "Older, and it changes only for corrections"),
        Release::Unstable => option(release.name(), "Unstable", "The newest version that there is"),
    }));
    if has_module || *now == Form::Module {
        let hint = "NixOS sets it up as well, which does more than the package alone";
        forms.push(option(MODULE, "NixOS module", hint));
    }
    forms
}

/// A place in a few words.
pub fn place(place: &Line, computers: &[Choosable]) -> String {
    let category = if place.category.is_empty() { "none" } else { &place.category };
    let computer = computers.iter().find(|(name, ..)| computers.len() > 1 && *name == place.list);
    let computer = match computer.map(|(_, text, _)| text.as_str()) {
        Some("This one") => ", only on this computer".into(),
        Some("All") => ", on all computers".into(),
        Some(list) => format!(", in {list}"),
        None => String::new(),
    };
    let form = match &place.form {
        Form::Package(None) => String::new(),
        Form::Package(Some(release)) => format!(", {}", release.name()),
        Form::Module => ", set up by NixOS".into(),
    };
    format!("{category}{computer}{form}")
}

/// The form with this name.
pub fn form(name: &str) -> Form {
    match name {
        MODULE => Form::Module,
        _ => Form::Package(Release::ALL.into_iter().find(|release| release.name() == name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_are_easy_to_read() {
        let text = "mpv is a player, based on the\n**MPlayer** and `mplayer2`.\n\n\nIt has:\n- one\n- two\n  lines\n";
        assert_eq!(
            plain(text),
            "mpv is a player, based on the MPlayer and mplayer2.\n\nIt has:\n· one\n· two lines"
        );
        assert_eq!(plain(""), "");
        assert_eq!(plain(&"ä".repeat(2000)).chars().count(), LONGEST + 1);
        let details = |text: &str, teams: &[&str]| Details {
            description: text.into(),
            maintainers: vec!["one".into()],
            teams: teams.iter().map(|name| name.to_string()).collect(),
            ..Details::default()
        };
        assert_eq!(prose(&details("A player.", &["two"])), "A player.\n\nKept by @one, team two");
        assert_eq!(prose(&details("", &[])), "Kept by @one");
    }

    #[test]
    fn what_comes_with_it() {
        let weight = |download, builds| {
            let weight = Weight { download, unpacked: 2 * download, builds, ..Weight::default() };
            brings(&weight)
        };
        assert_eq!(weight(0, 0), "nothing to download, it is on the disk");
        assert_eq!(weight(0, 1), "1 package to build here");
        assert_eq!(weight(84_000_000, 0), "84.0 MB to download, 168.0 MB on the disk");
    }

    #[test]
    fn why_it_is_here() {
        let why = |way: &[&str]| {
            let way = way.iter().map(|part| part.to_string()).collect();
            super::why(&Reason { way, size: 1, freed: None })
        };
        assert_eq!(why(&["system-path", "mpv", "ffmpeg"]), "mpv");
        assert_eq!(why(&["system-path", "ffmpeg"]), "your system, it is in the configuration");
        assert_eq!(why(&["etc", "steam", "ffmpeg"]), "etc › steam");
    }

    #[test]
    fn places_in_words() {
        let words = |files: &[&str], list: &str, form: Form| {
            let list_of =
                |name: &&str| List { name: name.to_string(), is_own: *name == "own", ..List::default() };
            let line = Line { list: list.into(), category: "Media".into(), is_on: true, form };
            place(&line, &computers(&files.iter().map(list_of).collect::<Vec<_>>()))
        };
        let usual = Form::default;
        assert_eq!(words(&["a"], "a", usual()), "Media");
        assert_eq!(words(&["a", "own"], "own", usual()), "Media, only on this computer");
        assert_eq!(words(&["a", "own"], "a", Form::Module), "Media, on all computers, set up by NixOS");
        assert_eq!(words(&["a", "b", "own"], "b", usual()), "Media, in b");
        assert_eq!(words(&["a"], "a", Form::Package(Some(Release::Stable))), "Media, stable");
    }

    #[test]
    fn where_it_can_come_from() {
        let names = |releases: &[Release], has_module, now: Form| {
            let forms = forms(releases, has_module, &now);
            forms.into_iter().map(|(_, text, _)| text).collect::<Vec<_>>().join(", ")
        };
        assert_eq!(names(&[], false, Form::default()), "Your release");
        assert_eq!(names(&[Release::Stable], true, Form::default()), "Your release, Stable, NixOS module");
        assert_eq!(names(&[], false, Form::Package(Some(Release::Unstable))), "Your release, Unstable");
    }
}
