//! The module about the store of Nix: how large it is, and how much of that is in use or can go.

use std::rc::Rc;

use gtk::{Orientation, prelude::*};

use super::{
    super::{
        App,
        data::Data,
        drawings::Lamps,
        narrow,
        page::Page,
        widgets::{column, px, set_text},
        words,
    },
    Need,
    module::{Headline, Module, at_bottom, data, ends},
};

/// Less than this is not worth to clean up.
const NOTHING: u64 = 1_000_000;

#[derive(Debug, Default, PartialEq)]
struct Story {
    large: String,
    rest: String,
    detail: String,
    /// What both parts are, and how much of the whole the second one is.
    parts: Option<(String, String, f64)>,
}

pub struct Store {
    pub module: Module,
    headline: Headline,
    detail: gtk::Label,
    lamps: Lamps,
    /// Below each other where there is little room.
    ends: gtk::Box,
    used: gtk::Label,
    free: gtk::Label,
}

impl Store {
    pub fn new(app: &Rc<App>) -> Self {
        let going = Rc::clone(app);
        let module = Module::new("Nix store", move || going.go(Page::Storage));
        let (headline, detail, foot) = (Headline::new(), data(""), column(6.0));
        let (used, free) = (data(""), data(""));
        free.add_css_class("bad");
        free.set_xalign(1.0);
        let (lamps, ends) = (Lamps::new(Some(&free)), ends(&used, &free));
        foot.append(&lamps.area);
        foot.append(&ends);
        at_bottom(&foot);
        module.add(&headline.widget);
        module.add(&detail);
        module.add(&foot);
        Self { module, headline, detail, lamps, ends, used, free }
    }

    pub fn update(&self, app: &App, first: Option<Need>) {
        self.module.set_marked(first == Some(Need::Storage));
        let is_narrow = narrow();
        let Story { large, rest, detail, parts } =
            story(&app.data.borrow(), app.busy.weighing.get(), is_narrow);
        self.headline.show(&large, &rest);
        set_text(&self.detail, &detail);
        // The room stays while nothing is known, so that nothing moves when it is.
        self.lamps.area.set_opacity(if parts.is_some() { 1.0 } else { 0.0 });
        let (used, free, part) = parts.unwrap_or_default();
        self.lamps.split(part);
        set_text(&self.used, &used);
        set_text(&self.free, &free);
        self.ends.set_orientation(if is_narrow { Orientation::Vertical } else { Orientation::Horizontal });
        self.ends.set_spacing(if is_narrow { 0 } else { px(12.0) });
        self.module.show("", &format!("{large} {rest}, {detail}, {used}, {free}"));
    }
}

fn story(known: &Data, is_weighing: bool, is_narrow: bool) -> Story {
    let usage = &known.usage;
    if usage.total == 0 {
        let (large, detail) = match () {
            () if !known.is_loaded => ("Reading", ""),
            () if is_weighing => ("Weighing", "Reading the whole store once"),
            () => ("Not weighed", "The page Storage reads the whole store"),
        };
        return Story { large: large.into(), detail: detail.into(), ..Story::default() };
    }
    let size = words::size(usage.total);
    let (number, unit) = size.split_once(' ').unwrap_or((&size, ""));
    // The title has to do where there is no room for more.
    let rest = if is_narrow { unit.into() } else { format!("{unit} on the disk") };
    let parts = if usage.free < NOTHING {
        ("all of it is in use".into(), String::new(), 0.0)
    } else {
        let used = words::size(usage.total.saturating_sub(usage.free));
        let part = usage.free as f64 / usage.total as f64;
        (format!("{used} in use"), format!("{} can go", words::size(usage.free)), part)
    };
    Story {
        large: number.into(),
        rest,
        detail: format!("{} packages", words::thousands(usage.packages)),
        parts: Some(parts),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::storage::Usage;

    fn known(total: u64, free: u64) -> Data {
        let usage = Usage { total, free, packages: 1727, ..Usage::default() };
        Data { is_loaded: true, usage, ..Data::default() }
    }

    #[test]
    fn both_parts_are_the_whole() {
        let story = story(&known(71_200_000_000, 17_300_000_000), false, false);
        assert_eq!(
            (&*story.large, &*story.rest, &*story.detail),
            ("71.2", "GB on the disk", "1,727 packages")
        );
        let (used, free, part) = story.parts.unwrap();
        assert_eq!((&*used, &*free), ("53.9 GB in use", "17.3 GB can go"));
        assert!((part - 0.243).abs() < 0.001);
    }

    #[test]
    fn a_clean_store_has_one_part() {
        let story = story(&known(71_200_000_000, 4096), false, true);
        assert_eq!(story.rest, "GB");
        assert_eq!(story.parts, Some(("all of it is in use".into(), String::new(), 0.0)));
    }

    #[test]
    fn unknown_is_not_empty() {
        assert_eq!(story(&Data::default(), false, false).large, "Reading");
        assert_eq!(story(&known(0, 0), true, false).large, "Weighing");
        assert_eq!(story(&known(0, 0), false, false).parts, None);
    }
}
