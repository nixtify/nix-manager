//! What the rows say about the generations, worked out without a window.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    super::{diff, words},
    compare::Difference,
};
use crate::engine::{generations::Generation, usage::Usage};

/// What fits in one line of the window stands in two where there is less room, or in three.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    Wide,
    Middle,
    Narrow,
}

impl Form {
    pub fn now() -> Self {
        match (super::super::wide(), super::super::narrow()) {
            (_, true) => Self::Narrow,
            (true, _) => Self::Wide,
            _ => Self::Middle,
        }
    }
}

/// Everything that the rows depend on.
pub struct Known<'a> {
    /// Newest first.
    pub list: &'a [Generation],
    /// So many of the newest stay.
    pub keep: usize,
    pub marked: &'a BTreeSet<u32>,
    /// Either those that are marked, or everything that is too old.
    pub leaving: &'a BTreeSet<u32>,
    pub differences: &'a BTreeMap<u32, Difference>,
    /// The most packages that any of them has changed.
    pub most: usize,
    pub usage: &'a Usage,
}

/// Which generation a dot stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dot {
    Running,
    Next,
    Marked,
    Leaving,
    Booted,
    Kept,
}

/// The line between two generations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Thread {
    /// Above the running system is what is still to come.
    Coming,
    Firm,
    /// What may go hangs on by a thread.
    Loose,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub dot: Dot,
    pub above: Option<Thread>,
    pub below: Option<Thread>,
    pub form: Form,
}

/// What is different from the generation before.
#[derive(Clone, Debug, PartialEq)]
pub enum Changed {
    /// New, gone and changed packages.
    Counts([usize; 3]),
    /// Why there are no numbers, in short and in more words.
    Words(String, String),
}

/// Everything that stands in a row.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub number: u32,
    /// How many digits the largest number has.
    pub digits: usize,
    pub date: String,
    pub ago: String,
    /// Each with its class.
    pub badges: Vec<(&'static str, &'static str)>,
    pub system: String,
    pub changed: Changed,
    /// What the stripes are measured against.
    pub most: usize,
    /// What only this one needs. There is no such column when all of them share everything.
    pub own_size: Option<String>,
    pub form: Form,
}

impl Known<'_> {
    pub fn before(&self, at: usize) -> Option<&Generation> {
        self.list.get(at + 1)
    }

    pub fn piece(&self, at: usize, form: Form) -> Piece {
        let one = &self.list[at];
        let has_marks = !self.marked.is_empty();
        let running = self.list.iter().position(|one| one.is_running);
        // From one generation to the next older one.
        let thread = |upper: usize| {
            if running.is_some_and(|running| upper < running) {
                Thread::Coming
            } else if !has_marks && upper + 1 >= self.keep.max(1) {
                Thread::Loose
            } else {
                Thread::Firm
            }
        };
        let dot = match () {
            () if one.is_running => Dot::Running,
            () if one.is_next => Dot::Next,
            () if self.leaving.contains(&one.number) => {
                if has_marks {
                    Dot::Marked
                } else {
                    Dot::Leaving
                }
            }
            () if one.is_booted => Dot::Booted,
            () => Dot::Kept,
        };
        Piece { dot, above: at.checked_sub(1).map(thread), below: self.before(at).map(|_| thread(at)), form }
    }

    pub fn row(&self, at: usize, form: Form) -> Row {
        let one = &self.list[at];
        let badges: Vec<_> = [
            (one.is_running, "Running", "new"),
            (one.is_booted && !one.is_running, "Started with", "mild"),
            (one.is_next && !one.is_running, "Next start", "good"),
        ]
        .into_iter()
        .filter_map(|(is_so, text, class)| is_so.then_some((text, class)))
        .collect();
        let date = match form {
            Form::Wide => words::date(one.created),
            Form::Middle => words::short_date(one.created, true),
            Form::Narrow => words::short_date(one.created, badges.is_empty()),
        };
        Row {
            number: one.number,
            digits: self.list[0].number.to_string().len(),
            date,
            ago: words::ago(one.created),
            badges,
            system: format!("NixOS {}  ·  Linux {}", words::release(&one.version), one.kernel),
            changed: self.changed(at),
            most: self.most,
            own_size: self.own_size(one.number),
            form,
        }
    }

    fn changed(&self, at: usize) -> Changed {
        let words = |short: &str, long: &str| Changed::Words(short.into(), long.into());
        let one = &self.list[at];
        let Some(before) = self.before(at) else {
            return words("The oldest one", "There is nothing to compare it with");
        };
        match self.differences.get(&one.number) {
            None => words("Comparing", "Finding out what is different"),
            Some(Difference::Gone(text)) => words("Not known", text),
            Some(Difference::Known(_)) if one.path == before.path => {
                words(&format!("Same as {}", before.number), "Both are exactly the same system")
            }
            Some(Difference::Known(changes)) if changes.list.is_empty() => {
                words("Only settings", "All packages are the same")
            }
            Some(difference) => Changed::Counts(counts(difference)),
        }
    }

    fn own_size(&self, number: u32) -> Option<String> {
        const LEAST: u64 = 1_000_000;
        let sizes = &self.usage.generations;
        if sizes.values().all(|(_, alone)| *alone < LEAST) {
            return None;
        }
        let alone = sizes.get(&number).map_or(0, |(_, alone)| *alone);
        Some(if alone < LEAST { String::new() } else { words::size(alone) })
    }
}

pub fn most(differences: &BTreeMap<u32, Difference>) -> usize {
    differences.values().map(|one| counts(one).iter().sum()).max().unwrap_or(0)
}

fn counts(difference: &Difference) -> [usize; 3] {
    match difference {
        Difference::Known(changes) => diff::KINDS.map(|kind| changes.count(kind)),
        Difference::Gone(_) => [0; 3],
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use crate::engine::{
        generations::older_than,
        store::{Change, Changes, Kind},
    };

    /// Asks about five generations. 12 comes with the next start, 11 is running, and the newest three stay.
    fn with<T>(
        marked: &[u32],
        differences: &[(u32, Difference)],
        usage: &Usage,
        ask: impl Fn(&Known) -> T,
    ) -> T {
        let one = |number| Generation {
            number,
            path: format!("/nix/store/system-{number}"),
            is_running: number == 11,
            is_booted: number == 11,
            is_next: number == 12,
            ..Generation::default()
        };
        let (list, keep): (Vec<Generation>, _) = ((8..13).rev().map(one).collect(), 3);
        let marked: BTreeSet<u32> = marked.iter().copied().collect();
        let leaving = if marked.is_empty() { older_than(&list, keep) } else { marked.clone() };
        let differences: BTreeMap<u32, Difference> = differences.iter().cloned().collect();
        let (list, marked, leaving, most) = (&list, &marked, &leaving, most(&differences));
        ask(&Known { list, keep, marked, leaving, differences: &differences, most, usage })
    }

    fn pieces(marked: &[u32]) -> Vec<(Dot, Option<Thread>)> {
        with(marked, &[], &Usage::default(), |known| {
            let pieces = (0..5).map(|at| known.piece(at, Form::Wide));
            pieces.map(|piece| (piece.dot, piece.below)).collect()
        })
    }

    #[test]
    fn the_line_says_what_comes_and_what_may_go() {
        use Thread::{Coming, Firm, Loose};
        let expected = [
            (Dot::Next, Some(Coming)),
            (Dot::Running, Some(Firm)),
            (Dot::Kept, Some(Loose)),
            (Dot::Leaving, Some(Loose)),
            (Dot::Leaving, None),
        ];
        assert_eq!(pieces(&[]), expected);
    }

    #[test]
    fn only_what_is_marked_goes() {
        use Thread::{Coming, Firm};
        let expected = [
            (Dot::Next, Some(Coming)),
            (Dot::Running, Some(Firm)),
            (Dot::Marked, Some(Firm)),
            (Dot::Kept, Some(Firm)),
            (Dot::Kept, None),
        ];
        assert_eq!(pieces(&[10]), expected);
    }

    #[test]
    fn a_row_says_what_changed_or_why_nobody_knows() {
        let change = |kind| Change {
            name: "mpv".into(),
            kind,
            before: String::new(),
            after: String::new(),
            growth: 0,
            is_chosen: true,
        };
        let changes = |list: Vec<Change>| Difference::Known(Rc::new(Changes { list, ..Changes::default() }));
        let known = [
            (12, changes(vec![change(Kind::Added), change(Kind::Added), change(Kind::Updated)])),
            (11, changes(Vec::new())),
            (10, Difference::Gone("It is not there any more".into())),
        ];
        let rows: Vec<Changed> = with(&[], &known, &Usage::default(), |known| {
            (0..5)
                .map(|at| known.row(at, Form::Wide))
                .inspect(|row| assert_eq!(row.most, 3))
                .map(|row| row.changed)
                .collect()
        });
        let words = |short: &str, long: &str| Changed::Words(short.into(), long.into());
        assert_eq!(
            rows,
            [
                Changed::Counts([2, 0, 1]),
                words("Only settings", "All packages are the same"),
                words("Not known", "It is not there any more"),
                words("Comparing", "Finding out what is different"),
                words("The oldest one", "There is nothing to compare it with"),
            ]
        );
    }

    #[test]
    fn sizes_have_a_column_only_where_there_are_some() {
        let sizes = |list: &[(u32, u64)]| {
            let generations = list.iter().map(|(number, alone)| (*number, (9_000_000_000, *alone))).collect();
            let usage = Usage { generations, ..Usage::default() };
            with(&[], &[], &usage, |known| [known.own_size(12), known.own_size(11)])
        };
        assert_eq!(sizes(&[(12, 5), (11, 0)]), [None, None]);
        assert_eq!(sizes(&[(12, 2_500_000), (11, 5)]), [Some("2.5 MB".into()), Some(String::new())]);
    }
}
