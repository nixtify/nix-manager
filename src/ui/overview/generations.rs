//! The module about generations: how many there are, with a block for each of the last ones.

use std::rc::Rc;

use gtk::{pango::EllipsizeMode, prelude::*};

use super::{
    super::{
        App, narrow,
        page::Page,
        widgets::{label, line, set_class, set_text},
        words,
    },
    module::{Headline, Module, at_bottom, data, is_console},
};
use crate::engine::generations::Generation;

/// The most blocks that ever fit.
const BLOCKS: usize = 7;

/// How a block looks. The words are its classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Running,
    /// What the computer starts with, if that is another one.
    Next,
    Old,
    /// Says how many more there are.
    Rest,
    /// Only takes room. A few of them do not have to fill the whole width.
    Nothing,
}

impl Kind {
    const ALL: [(Self, &'static str); 5] = [
        (Self::Running, "running"),
        (Self::Next, "next"),
        (Self::Old, "old"),
        (Self::Rest, "rest"),
        (Self::Nothing, "none"),
    ];
}

pub struct Generations {
    pub module: Module,
    headline: Headline,
    detail: gtk::Label,
    row: gtk::Box,
    blocks: [gtk::Label; BLOCKS],
}

impl Generations {
    pub fn new(app: &Rc<App>) -> Self {
        let going = Rc::clone(app);
        let module = Module::new("Generations", move || going.go(Page::Generations));
        let (headline, detail, row) = (Headline::new(), data(""), line(6.0));
        row.set_homogeneous(true);
        let blocks = std::array::from_fn(|_| {
            let block = label("", &["block"]);
            block.set_ellipsize(EllipsizeMode::None);
            block.set_xalign(0.5);
            row.append(&block);
            block
        });
        at_bottom(&row);
        module.add(&headline.widget);
        module.add(&detail);
        module.add(&row);
        Self { module, headline, detail, row, blocks }
    }

    pub fn update(&self, app: &App) {
        let (known, is_narrow) = (app.data.borrow(), narrow());
        let list = &known.generations;
        let running = known.running().map(|one| format!("{} is running", one.number)).unwrap_or_default();
        let (large, rest, detail) = match list.first() {
            // The title has to do where there is no room for more.
            Some(newest) => {
                let rest = if is_narrow { "" } else { "on this computer" };
                (list.len().to_string(), rest, how_it_goes_on(list, newest))
            }
            None if known.is_loaded => ("None".into(), "", "This system has no list of them".into()),
            None => ("Reading".into(), "", String::new()),
        };
        self.headline.show(&large, rest);
        set_text(&self.detail, &detail);
        self.row.set_opacity(if list.is_empty() { 0.0 } else { 1.0 });
        let places = match () {
            () if is_narrow => 4,
            () if is_console() => BLOCKS,
            () => 6,
        };
        let blocks = blocks(list, places);
        for (at, block) in self.blocks.iter().enumerate() {
            let (text, kind) = blocks.get(at).cloned().unwrap_or((String::new(), Kind::Nothing));
            block.set_visible(at < places);
            set_text(block, &text);
            for (one, class) in Kind::ALL {
                set_class(block, class, one == kind);
            }
        }
        self.module.show(if is_narrow { "" } else { &running }, &format!("{large}, {running}, {detail}"));
    }
}

fn how_it_goes_on(list: &[Generation], newest: &Generation) -> String {
    match list.iter().find(|one| one.is_next && !one.is_running) {
        Some(next) => format!("{} starts next", next.number),
        None => format!("Changed {}", words::ago(newest.created)),
    }
}

/// The newest ones in the order in which they were made, as many as there are places. The list has the newest first.
fn blocks(list: &[Generation], places: usize) -> Vec<(String, Kind)> {
    let hidden = if list.len() > places { list.len() + 1 - places } else { 0 };
    let rest = (hidden > 0).then(|| (format!("+{hidden}"), Kind::Rest));
    let shown = list[..list.len() - hidden].iter().rev().map(|one| {
        let kind = match () {
            () if one.is_running => Kind::Running,
            () if one.is_next => Kind::Next,
            () => Kind::Old,
        };
        (one.number.to_string(), kind)
    });
    rest.into_iter().chain(shown).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_ones_are_seen() {
        let one = |number| Generation { number, is_running: number == 3, ..Generation::default() };
        let list = [4, 3, 2, 1].map(one);
        let words = |places| blocks(&list, places).into_iter().map(|(text, _)| text).collect::<Vec<_>>();
        assert_eq!(words(7), ["1", "2", "3", "4"]);
        assert_eq!(words(4), ["1", "2", "3", "4"]);
        assert_eq!(words(3), ["+2", "3", "4"]);
        assert_eq!(blocks(&list, 3)[1].1, Kind::Running);
        assert!(blocks(&[], 4).is_empty());
    }
}
