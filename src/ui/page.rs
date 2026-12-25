//! The pages: which there are, what each of them has to be able to do, and how they learn what is different.

use std::{
    cell::{Cell, RefCell},
    ops::BitOr,
    rc::Rc,
};

use gtk::{StackTransitionType, gdk, prelude::*};

use super::{
    App, activity, bar::Bar, dots::DotsPage, filled::Filled, generations::Generations, overview::Overview,
    performance::Performance, programs::Programs, settings::SettingsPage, spot, storage::Storage,
    system::System, updates::Updates,
};
use crate::config::WindowMode;

/// How long one page takes to become another one, in milliseconds.
pub const FADE: u32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Page {
    Overview,
    Updates,
    Generations,
    Storage,
    Programs,
    /// Only on a computer with `dots`.
    Dots,
    Performance,
    System,
    /// The job. Its button is the place for the job in the sidebar.
    Activity,
    Settings,
}

impl Page {
    pub const ALL: [Self; 10] = [
        Self::Overview,
        Self::Updates,
        Self::Generations,
        Self::Storage,
        Self::Programs,
        Self::Dots,
        Self::Performance,
        Self::System,
        Self::Activity,
        Self::Settings,
    ];

    /// These two stand at the end of the navigation, so that nothing else moves when one comes and goes.
    pub fn is_last(self) -> bool {
        matches!(self, Self::Activity | Self::Settings)
    }

    /// What it is for, if the program is whole without it. Then the settings can leave it out of the navigation.
    pub fn optional(self) -> Option<&'static str> {
        match self {
            Self::Programs => Some("Search, install and remove programs"),
            Self::Dots => Some("Folders of ~/.config that dots keeps"),
            Self::Performance => Some("What keeps the computer busy"),
            Self::System => Some("Switches, desktop and start"),
            _ => None,
        }
    }

    pub fn named(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|page| page.name().eq_ignore_ascii_case(word))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Updates => "Updates",
            Self::Generations => "Generations",
            Self::Storage => "Storage",
            Self::Programs => "Programs",
            Self::Dots => "Dots",
            Self::Performance => "Performance",
            Self::System => "System",
            Self::Settings => "Settings",
            Self::Activity => "Activity",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Overview => "home",
            Self::Updates => "refresh",
            Self::Generations => "layers",
            Self::Storage => "drive",
            Self::Programs => "box",
            Self::Dots => "link",
            Self::Performance => "cpu",
            Self::System => "switches",
            Self::Settings => "settings",
            Self::Activity => "flake",
        }
    }

    /// The Overview and the settings never have anything to do, and use the room. In the side panel the bar is also the
    /// place for a job, but the Overview has a module for that.
    fn has_bar(self, has_job: bool) -> bool {
        match self {
            Self::Overview => false,
            Self::Settings => has_job,
            _ => true,
        }
    }

    fn build(self, app: &Rc<App>) -> Rc<dyn Living> {
        let fill = match self {
            Self::Overview => return Rc::new(Overview::new(app)),
            Self::Updates => return Rc::new(Updates::new(app)),
            Self::Programs => return Programs::new(app),
            Self::Dots => return Rc::new(DotsPage::new(app)),
            Self::Performance => return Performance::new(app),
            Self::Generations => return Rc::new(Generations::new(app)),
            Self::Storage => return Rc::new(Storage::new(app)),
            Self::System => return Rc::new(System::new(app)),
            Self::Settings => return Rc::new(SettingsPage::new(app)),
            Self::Activity => return Rc::new(activity::Activity::new(app)),
        };
        Rc::new(Filled::new(app, self, fill))
    }
}

/// What is different since a page was in line with the state of the program. Several of these can come together, above
/// all when somebody comes back to a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct What(u8);

impl What {
    pub const NOTHING: Self = Self(0);
    /// What is known about the system, its configuration and its sources, and whether the program is finding that out.
    pub const DATA: Self = Self(1);
    /// What somebody has chosen, typed or opened.
    pub const CHOICE: Self = Self(1 << 1);
    /// What the chosen update would bring.
    pub const PREVIEW: Self = Self(1 << 2);
    /// A job has started or ended.
    pub const JOB: Self = Self(1 << 3);
    /// Colors. Only text that has a color written into it needs to know, everything else takes them by itself.
    pub const LOOK: Self = Self(1 << 4);
    /// A job goes on. This comes many times in a second, and how far it is stands in its `Live`.
    pub const BEAT: Self = Self(1 << 5);
    pub const ALL: Self = Self(u8::MAX);

    /// Whether at least one of these is among them.
    pub fn has(self, any: Self) -> bool {
        self.0 & any.0 != 0
    }
}

impl BitOr for What {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// A page. It is built once, when somebody first looks at it, and is the same widget from then on. Its position, its
/// focus and what is typed there stay, whatever happens to the data and wherever somebody goes in between.
///
/// It shows the state of the `App` and has none of its own: what somebody chooses goes into `App::choices`, and
/// `App::changed` brings it back through `update`. That is how it survives a window that closes.
pub trait Living {
    fn widget(&self) -> gtk::Widget;

    /// Brings the page in line. It is only asked while somebody can see the page, and touches only what is different.
    fn update(&self, what: What);

    /// What stands in the bar, asked after every update. Without anything to do right now, the bar is there and empty.
    fn bar(&self) -> Bar;

    /// Somebody looks at the page now, or not any more. For what moves or measures on its own.
    fn shown(&self, _is_shown: bool) {}

    /// A key without Ctrl or Alt that nothing with the focus wanted for itself. Says whether the page did something.
    fn press(&self, _key: gdk::Key) -> bool {
        false
    }

    /// Esc takes back one thing that somebody has opened or chosen. Says whether there was one.
    fn back(&self) -> bool {
        false
    }
}

struct Built {
    page: Page,
    living: Rc<dyn Living>,
    /// What it has not heard of yet, because it was away.
    missed: Cell<What>,
}

/// The pages of one window, as far as somebody has looked at them.
pub struct Pages {
    pub stack: gtk::Stack,
    built: RefCell<Vec<Built>>,
    /// The one that somebody sees.
    seen: Cell<Option<Page>>,
}

impl Pages {
    pub fn new(has_animations: bool) -> Self {
        let stack = gtk::Stack::builder().hexpand(true).vexpand(true).vhomogeneous(false).build();
        if has_animations {
            stack.set_transition_type(StackTransitionType::Crossfade);
            stack.set_transition_duration(FADE);
        }
        Self { stack, built: RefCell::default(), seen: Cell::default() }
    }

    fn find(&self, page: Page) -> Option<Rc<dyn Living>> {
        self.built.borrow().iter().find(|built| built.page == page).map(|built| Rc::clone(&built.living))
    }

    fn get(&self, app: &Rc<App>, page: Page) -> Rc<dyn Living> {
        self.find(page).unwrap_or_else(|| {
            let living = page.build(app);
            self.stack.add_named(&living.widget(), Some(page.name()));
            self.built.borrow_mut().push(Built {
                page,
                living: Rc::clone(&living),
                missed: Cell::new(What::ALL),
            });
            living
        })
    }

    fn miss(&self, pages: &[Page], what: What) {
        for built in self.built.borrow().iter().filter(|built| pages.contains(&built.page)) {
            built.missed.set(built.missed.get() | what);
        }
    }

    /// How far everything is scrolled on the page that somebody sees.
    pub fn positions(&self) -> Vec<f64> {
        let scrollers = self.stack.visible_child().map(|page| scrollers(&page)).unwrap_or_default();
        scrollers.iter().map(|scroller| scroller.vadjustment().value()).collect()
    }

    /// Scrolls everything on this page to where it was in another window, as soon as it has its size.
    pub fn go_back_to(&self, positions: Vec<f64>) {
        let scrollers = self.stack.visible_child().map(|page| scrollers(&page)).unwrap_or_default();
        for (scroller, position) in
            scrollers.into_iter().zip(positions).filter(|(_, position)| *position > 0.0)
        {
            let waits = Cell::new(true);
            scroller.vadjustment().connect_changed(move |adjustment| {
                if waits.get() && adjustment.upper() > adjustment.page_size() {
                    waits.set(false);
                    adjustment.set_value(position);
                }
            });
        }
    }

    /// What a page has to catch up with. It counts as done.
    fn missed(&self, page: Page) -> What {
        let built = self.built.borrow();
        built.iter().find(|built| built.page == page).map_or(What::NOTHING, |built| built.missed.take())
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        if let Some(living) = self.seen.take().and_then(|page| self.find(page)) {
            living.shown(false);
        }
    }
}

impl App {
    fn pages(&self) -> Option<Rc<Pages>> {
        self.view.borrow().as_ref().map(|view| Rc::clone(&view.pages))
    }

    /// Whether the page makes sense on this computer. A window finds that out when it opens.
    pub(super) fn has_page(&self, page: Page) -> bool {
        page != Page::Dots || self.dots.borrow().place.is_some()
    }

    /// The pages of the navigation in their order, without the two at its end. One that is left out in the settings is
    /// among them for as long as somebody looks at it.
    pub(super) fn pages_here(&self) -> Vec<Page> {
        let ui = &self.settings.borrow().ui;
        let is_hidden =
            |page: Page| page.optional().is_some() && ui.hides(page.name()) && page != self.page.get();
        let is_here = |page: &Page| !page.is_last() && self.has_page(*page) && !is_hidden(*page);
        Page::ALL.into_iter().filter(is_here).collect()
    }

    /// The keys that lead to a page.
    pub(super) fn keys_to(&self, page: Page) -> Option<String> {
        if page == Page::Settings {
            return Some("Ctrl+,".into());
        }
        self.pages_here().iter().position(|other| *other == page).map(|at| format!("Ctrl+{}", at + 1))
    }

    /// Shows a page.
    pub(super) fn go(self: &Rc<Self>, page: Page) {
        let page = if self.has_page(page) { page } else { Page::Overview };
        self.page.set(page);
        let Some(pages) = self.pages() else { return };
        let has_bar = || self.view.borrow().as_ref().is_some_and(|view| view.dock.widget.is_visible());
        let had_bar = has_bar();
        let living = pages.get(self, page);
        let before = pages.seen.replace(Some(page));
        let is_other = before != Some(page);
        if let Some(before) = before.filter(|_| is_other).and_then(|before| pages.find(before)) {
            before.shown(false);
        }
        self.catch_up();
        if is_other {
            living.shown(true);
            self.show_bar();
        }
        if let Some(view) = &*self.view.borrow() {
            view.sidebar.choose(self, page);
        }
        // The old page would lose the room for the bar, or get it, while it fades out.
        let fade =
            if has_bar() == had_bar { pages.stack.transition_type() } else { StackTransitionType::None };
        pages.stack.set_visible_child_full(page.name(), fade);
    }

    /// Lets the page take back one thing before Esc closes the window.
    pub(super) fn step_back(&self) -> bool {
        self.pages().and_then(|pages| pages.find(self.page.get())).is_some_and(|living| living.back())
    }

    pub(super) fn press(&self, key: gdk::Key) -> bool {
        self.pages().and_then(|pages| pages.find(self.page.get())).is_some_and(|living| living.press(key))
    }

    /// Tells all pages what is different. Those that are away hear of it when somebody comes back to them.
    pub(super) fn changed(self: &Rc<Self>, what: What) {
        self.changed_on(&Page::ALL, what);
    }

    /// The same for something that only some pages show.
    pub(super) fn changed_on(self: &Rc<Self>, on: &[Page], what: What) {
        if let Some(pages) = self.pages() {
            pages.miss(on, what);
            self.catch_up();
        }
    }

    /// Brings the page that somebody sees in line, and everything around it.
    fn catch_up(self: &Rc<Self>) {
        let Some(pages) = self.pages() else { return };
        let missed = pages.missed(self.page.get());
        if missed != What::NOTHING {
            pages.get(self, self.page.get()).update(missed);
        }
        self.show_bar();
        self.update_spot();
    }

    /// Brings the bar in line with what the page says. In the side panel, a job is more important than that.
    pub(super) fn show_bar(self: &Rc<Self>) {
        let Some(living) = self.pages().and_then(|pages| pages.find(self.page.get())) else { return };
        let is_panel = self.view.borrow().as_ref().is_some_and(|view| view.form == WindowMode::Panel);
        let bar = match &*self.job.borrow() {
            Some(job)
                if is_panel
                    && self.page.get() != Page::Activity
                    && !(job.is_in_place() && self.page.get() == Page::Dots) =>
            {
                spot::in_bar(self, job)
            }
            _ => living.bar(),
        };
        if let Some(view) = &*self.view.borrow() {
            view.dock.widget.set_visible(self.page.get().has_bar(is_panel && self.is_working()));
            view.dock.show(bar);
        }
    }
}

fn scrollers(widget: &gtk::Widget) -> Vec<gtk::ScrolledWindow> {
    let own = widget.downcast_ref::<gtk::ScrolledWindow>().cloned();
    let children = std::iter::successors(widget.first_child(), WidgetExt::next_sibling);
    own.into_iter().chain(children.flat_map(|child| scrollers(&child))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_goes_moves_no_number_of_those_that_stay() {
        let is_optional: Vec<bool> = Page::ALL
            .into_iter()
            .filter(|page| !page.is_last())
            .map(|page| page.optional().is_some())
            .collect();
        assert!(is_optional.is_sorted());
    }

    #[test]
    fn what_is_missed_adds_up() {
        let missed = What::DATA | What::JOB;
        assert!(missed.has(What::DATA) && missed.has(What::JOB | What::LOOK));
        assert!(!missed.has(What::CHOICE) && !What::NOTHING.has(What::ALL));
        assert_eq!(missed | What::NOTHING, missed);
    }
}
