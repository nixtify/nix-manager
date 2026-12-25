//! What is wrong with the computer. On a good day this is not there.

use gtk::{Orientation, prelude::*};

use super::{
    super::{
        App,
        data::Data,
        narrow,
        widgets::{Slot, card, icon, label, line, titled},
        words,
    },
    Need,
    module::is_console,
    whole_on_hover,
};

pub struct Health {
    pub widget: gtk::Widget,
    /// Every problem, and whether they stand below each other.
    wrong: Slot<(Vec<String>, bool)>,
}

impl Health {
    pub fn new() -> Self {
        let (card, wrong) = (card(0.0), Slot::new());
        card.add_css_class("wrong");
        card.append(&wrong.place);
        let widget = if is_console() {
            let whole = titled("Attention", None, &card);
            whole.first_child().inspect(|head| head.add_css_class("wrong"));
            whole
        } else {
            card.upcast()
        };
        Self { widget, wrong }
    }

    pub fn update(&self, app: &App, first: Option<Need>) {
        let wrong = wrong(&app.data.borrow(), first);
        self.widget.set_visible(!wrong.is_empty());
        self.wrong.show((wrong, narrow()), |place, (wrong, is_narrow)| {
            let row = line(if *is_narrow { 8.0 } else { 28.0 });
            row.set_orientation(if *is_narrow { Orientation::Vertical } else { Orientation::Horizontal });
            for text in wrong {
                let part = line(10.0);
                let words = label(text, if is_console() { &["mono"] } else { &[] });
                words.set_wrap(true);
                words.set_lines(2);
                whole_on_hover(&words);
                part.append(&icon("alert"));
                part.append(&words);
                row.append(&part);
            }
            place.append(&row);
        });
    }
}

fn wrong(known: &Data, first: Option<Need>) -> Vec<String> {
    let mut wrong = Vec::new();
    if let failed @ [_, ..] = &known.health.failed[..] {
        wrong.push(format!("{} failed: {}", words::count(failed.len(), "service"), failed.join(", ")));
    }
    if let Some(boot) = known.health.boot {
        wrong.push(format!("Only {} left on /boot, too little for one more kernel", words::size(boot.left)));
    }
    // The module about updates says this if there is nothing more important.
    if known.needs_restart && first != Some(Need::Restart) {
        wrong.push("The kernel from before the last update still runs".into());
    }
    wrong
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::facts;

    #[test]
    fn every_problem_is_said_once() {
        assert!(wrong(&Data::default(), None).is_empty());
        let health = facts::Health { failed: vec!["cups".into(), "sshd".into()], ..Default::default() };
        let known = Data { health, needs_restart: true, ..Data::default() };
        assert_eq!(wrong(&known, Some(Need::Restart)), ["2 services failed: cups, sshd"]);
        assert_eq!(wrong(&known, Some(Need::Updates)).len(), 2);
    }
}
