//! What stands in the bar below the page: how many programs are old, or what can be done with the chosen one.

use super::{
    Performance,
    ending::{Stage, obstacle},
    order::{is_current, is_old},
    program::Subject,
};
use crate::{
    engine::check::now,
    ui::{
        bar::{Action, Bar},
        words::{count, moment},
    },
};

impl Performance {
    /// A question comes first, then what can be done with the chosen program.
    pub(super) fn offer(&self) -> Bar {
        let choice = self.choice();
        if let Some(shown) = self.endings().shown() {
            return self.question(shown.title, shown.detail, shown.stage);
        }
        let hold = self.hold();
        if let Some(bar) = self.with_subject(&choice, |subject| self.chosen(&subject)) {
            return bar;
        }
        if self.feed().is_held() {
            let detail = format!("Your programs go on. Stopped: {}", moment(choice.held));
            return Bar::new("The numbers stand still", detail).action(hold.best());
        }
        let record = self.feed().record.borrow();
        let Some(now) = &record.moment else { return Bar::default() };
        let old: Vec<&str> =
            now.groups.iter().filter(|group| is_old(&group.origin)).map(|group| &*group.name).collect();
        let is_only_old = choice.wish.is_only_old;
        let detail = format!("{}. Open them again to get the new one.", old.join(", "));
        let bar = match old.len() {
            0 => {
                let all = now.groups.len();
                match now.groups.iter().filter(|group| is_current(&group.origin)).count() {
                    0 => Bar::new(count(all, "program"), "None of them is known to come from the system"),
                    known => Bar::new(
                        "No old version running",
                        format!("{known} of {all} come from the system, in the version that it has now"),
                    ),
                }
            }
            1 => Bar::new("1 old version running", detail),
            all => Bar::new(format!("{all} old versions running"), detail),
        };
        if old.is_empty() && !is_only_old {
            return bar.action(hold);
        }
        let me = self.me.clone();
        let words = if is_only_old { ["Show all"; 2] } else { ["Show old ones", "Show old"] };
        let show = Action::new("", words[0], move || {
            if let Some(page) = me.upgrade() {
                page.choose(|choice| choice.wish.is_only_old = !is_only_old);
                page.processes.start();
            }
        });
        bar.action(hold).action(show.short(words[1]))
    }

    /// Runs something of this page, if it is still there.
    fn run(&self, act: impl Fn(&Self) + 'static) -> impl Fn() + 'static {
        let me = self.me.clone();
        move || {
            if let Some(page) = me.upgrade() {
                act(&page);
            }
        }
    }

    /// Lets the numbers stand still, or go on.
    fn hold(&self) -> Action {
        let is_held = self.feed().is_held();
        let turn = self.run(move |page| {
            page.feed().hold(!is_held);
            page.choose(|choice| choice.held = now());
        });
        if is_held {
            Action::new("play", "Go on", turn).hint("Show what happens right now")
        } else {
            let hint = "The numbers on this page stand still. Your programs go on";
            Action::new("pause", "Pause view", turn).short("Pause").hint(hint).quiet()
        }
    }

    fn chosen(&self, subject: &Subject) -> Bar {
        let end = Action::new("stop", "End", self.run(Self::ask_to_end)).hint("Ask it to close (T)");
        let obstacle = obstacle(subject);
        let end = end.ready(obstacle.is_none());
        let detail =
            obstacle.unwrap_or_else(|| match (subject.process, subject.group.processes.as_slice()) {
                (Some(process), _) => format!("Process {} of {}", process.id.number, subject.group.name),
                (None, [only]) => format!("One process of yours, number {}", only.id.number),
                (None, all) => format!("{} of yours", count(all.len(), "process")),
            });
        Bar::new(subject.name(), detail).action(self.hold()).action(end)
    }

    fn question(&self, title: String, detail: String, stage: Stage) -> Bar {
        let bar = Bar::new(title, detail);
        let back = |page: &Self| page.processes.take_keyboard();
        match stage {
            Stage::Asked(_) => {
                let end = self.run(move |page| {
                    back(page);
                    page.endings().end();
                });
                let keep = self.run(move |page| {
                    page.endings().keep();
                    back(page);
                });
                bar.action(Action::new("stop", "End", end))
                    .action(Action::new("", "Keep", keep).hint("Leave it as it is (Esc)").best())
            }
            Stage::Closing => bar,
            Stage::Stuck => bar
                .action(Action::new("stop", "Force", self.run(|page| page.endings().force())).hint("K"))
                .action(
                    Action::new("", "Wait", self.run(|page| page.endings().wait()))
                        .hint("Give it more time")
                        .best(),
                ),
        }
    }
}
