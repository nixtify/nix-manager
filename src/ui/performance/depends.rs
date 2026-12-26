//! What a program means for the rest of the desktop, so that nobody closes or halts more than was meant.

use super::program::Subject;
use crate::engine::{groups::Group, performance::Moment, processes::Process};

/// What else goes along with a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dependent {
    /// Nix Manager itself.
    Window,
    Session,
    Desktop,
    /// A part of the desktop that others do not need.
    Shell,
    /// Something that has started this window.
    Starter,
}

impl Dependent {
    /// `processes` are those of the group that something is to happen to.
    pub fn of(moment: &Moment, group: &Group, processes: &[Process]) -> Option<Self> {
        Self::among(group, processes, &above(moment, std::process::id()))
    }

    /// `above` begins with this program here.
    fn among(group: &Group, processes: &[Process], above: &[u32]) -> Option<Self> {
        let names = [&*group.name, &*group.family];
        let is_one_of =
            |list: &[&str]| names.iter().any(|name| list.iter().any(|one| one.eq_ignore_ascii_case(name)));
        let has = |number: &u32| processes.iter().any(|process| process.id.number == *number);
        match () {
            () if above.first().is_some_and(has) => Some(Self::Window),
            () if is_one_of(&SESSIONS) => Some(Self::Session),
            () if is_one_of(&DESKTOPS) => Some(Self::Desktop),
            () if is_one_of(&SHELLS) => Some(Self::Shell),
            () if above.iter().any(has) => Some(Self::Starter),
            () => None,
        }
    }

    /// What is gone with it when it ends.
    pub fn warning(self) -> &'static str {
        match self {
            Self::Window => "That is this window. It closes with it.",
            Self::Session => "Your whole session depends on it, and closes with it.",
            Self::Desktop => "Your desktop runs in it. All windows close with it.",
            Self::Shell => "It is a part of your desktop. You may have to log in again to get it back.",
            Self::Starter => "Nix Manager was started by it, and can close with it.",
        }
    }

    /// Why it cannot be halted: nobody could let it go on any more.
    pub fn need(self) -> Option<&'static str> {
        match self {
            Self::Window => Some("That is this window. Nobody could wake it up again."),
            Self::Session | Self::Desktop => Some("Your desktop needs it. Nobody could wake it up again."),
            Self::Starter => Some("Nix Manager was started by it, and may need it to wake it up again."),
            Self::Shell => None,
        }
    }
}

/// A process and everything that it was started by, up to the first one.
fn above(moment: &Moment, number: u32) -> Vec<u32> {
    let all = || moment.groups.iter().flat_map(|group| &group.processes);
    let parent = |number: &u32| all().find(|one| one.id.number == *number).map(|one| one.parent);
    // Not without an end, because the parents can be from a moment ago.
    std::iter::successors(Some(number), parent).take_while(|number| *number > 1).take(64).collect()
}

/// Programs that a desktop consists of. Without them, more than their own window is gone.
const DESKTOPS: [&str; 18] = [
    "niri",
    "hyprland",
    "sway",
    "river",
    "labwc",
    "wayfire",
    "weston",
    "mango",
    "mangowc",
    "gnome-shell",
    "kwin_wayland",
    "kwin_x11",
    "cosmic-comp",
    "xorg",
    "x",
    "i3",
    "bspwm",
    "xwayland",
];
const SESSIONS: [&str; 8] = [
    "systemd",
    "dbus-broker",
    "dbus-daemon",
    "dbus-broker-launch",
    "login",
    "greetd",
    "gdm-session-worker",
    "sddm-helper",
];
const SHELLS: [&str; 7] = ["noctalia", "noctalia-shell", "quickshell", "waybar", "ags", "eww", "plasmashell"];

/// Why nothing at all can happen to this, in a sentence.
pub fn obstacle(subject: &Subject) -> Option<String> {
    let group = subject.group;
    let is_own = subject.process.map_or(group.is_own, |process| process.is_own);
    if group.is_kernel {
        Some("Part of the kernel, so it stays".into())
    } else if !is_own {
        Some(format!("Belongs to {}, so it stays", group.user))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::processes::Id;

    fn process(number: u32, parent: u32) -> Process {
        Process { id: Id { number, start: 1 }, parent, is_own: true, ..Process::default() }
    }

    fn group(name: &str, processes: Vec<Process>) -> Group {
        let (family, user) = (name.into(), "demo".into());
        Group { name: name.into(), family, user, is_own: true, processes, ..Group::default() }
    }

    #[test]
    fn what_takes_more_with_it() {
        let groups = vec![
            group("niri", vec![process(10, 1)]),
            group("ghostty", vec![process(20, 10)]),
            group("fish", vec![process(30, 20), process(31, 20)]),
            group("nix-manager", vec![process(40, 30)]),
        ];
        let moment = Moment { groups, ..Moment::default() };
        let above = above(&moment, 40);
        assert_eq!(above, [40, 30, 20, 10]);
        let among = |at: usize| {
            let group: &Group = &moment.groups[at];
            Dependent::among(group, &group.processes, &above)
        };
        assert_eq!(among(0), Some(Dependent::Desktop));
        assert_eq!(among(1), Some(Dependent::Starter));
        assert_eq!(among(3), Some(Dependent::Window));
        // One that runs beside it has nothing to do with it.
        let fish = &moment.groups[2];
        assert_eq!(Dependent::among(fish, &fish.processes[1..], &above), None);
        let alone = |name: &str| Dependent::among(&group(name, Vec::new()), &[], &[]);
        assert_eq!(
            (alone("systemd"), alone("Hyprland")),
            (Some(Dependent::Session), Some(Dependent::Desktop))
        );
        assert_eq!((alone("waybar"), alone("firefox")), (Some(Dependent::Shell), None));
    }

    #[test]
    fn only_what_can_be_woken_up_is_halted() {
        for one in [Dependent::Window, Dependent::Session, Dependent::Desktop, Dependent::Starter] {
            assert!(one.need().is_some(), "{one:?}");
        }
        assert_eq!(Dependent::Shell.need(), None);
    }

    #[test]
    fn what_belongs_to_others_stays() {
        let own = group("fish", vec![process(1, 0)]);
        assert_eq!(obstacle(&Subject { group: &own, process: None }), None);
        let foreign = Group { is_own: false, user: "root".into(), ..own.clone() };
        let subject = Subject { group: &foreign, process: None };
        assert_eq!(obstacle(&subject).unwrap(), "Belongs to root, so it stays");
        let kernel = Group { is_kernel: true, ..foreign };
        assert!(obstacle(&Subject { group: &kernel, process: None }).unwrap().contains("kernel"));
    }
}
