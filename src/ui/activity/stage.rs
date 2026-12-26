//! What a job shows while it runs: its steps with everything about the one that runs, and beside them the logo that grows
//! with the packages and how fast they arrive.

use std::{
    cell::{Cell, OnceCell, RefCell},
    iter::successors,
};

use gtk::{Orientation, glib, prelude::*, subclass::prelude::*};

use super::{
    super::{
        logo::{Logo, Mode},
        motion,
        motion::{Motor, Spring},
        narrow,
        pane::Pane,
        style::GAP,
        widgets::{clear, label, px, pxf},
        words,
    },
    arrival::{DOWN, Entrance},
    counting::Counting,
    latest::Latest,
    load::Load,
    network::Network,
    pen::moved,
    sources::Sources,
    verses::Verses,
};
use crate::{
    config::Detail,
    engine::{
        live::{Item, ItemKind, ItemState, Live, State, Step, StepState},
        prepare, storage,
    },
};

/// The side with the logo and with what is done: from this width on there is room for it, and it gets this part of the
/// width. Without it there is no logo, and what is done stands below the steps.
const BESIDE: f32 = 700.0;
const SIDE: f32 = 0.36;
const SIDES: (f32, f32) = (290.0, 500.0);
/// What the logo takes at most of a low window.
const LOGO: f32 = 0.5;
/// What is done comes in a little later than everything else of its step, in seconds.
const LATER: f64 = 0.1;
/// How many packages in progress can be read at once, and how many of them in the side panel.
const ROWS: (usize, usize) = (6, 3);

/// A job on the page. It stays the same as long as the job runs, so that nothing flickers and every spring can swing
/// out.
pub struct Stage {
    pub frame: Frame,
    verses: Verses,
    bodies: Vec<Body>,
    picture: Pane,
    logo: Logo,
    network: Network,
    latest: Latest,
    live: Live,
    /// The step that was shown last.
    step: Cell<Option<usize>>,
    is_closed: Cell<bool>,
}

/// The details of a step.
enum Body {
    Sources(Sources),
    Load(Box<Load>),
    Counting(Counting),
}

impl Stage {
    pub fn new(live: &Live) -> Self {
        let titles: Vec<String> = live.lock().steps.iter().map(|step| step.name.to_string()).collect();
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        // A new system waits for somebody before it takes over.
        let next = if titles.last() == Some(&prepare::COMPARE) { prepare::SWITCH } else { "" };
        let verses = Verses::new(&titles, next);
        let body = |(at, title): (usize, &&str)| Body::new(title, verses.body(at));
        let bodies = titles.iter().enumerate().map(body).collect();
        let build = titles.iter().position(|title| *title == prepare::BUILD);
        let picture_of = picture_of(&titles);
        let (picture, logo) = (Pane::new(picture_of.unwrap_or_default()), Logo::new());
        logo.set_vexpand(true);
        logo.add_css_class("content");
        picture.add_row(&logo);
        let (network, latest) = (Network::new(), Latest::new());
        let (latest_pane, network_pane) = (latest.pane.clone(), network.pane.clone());
        let parts = Parts {
            verses: verses.clone(),
            picture: picture.clone(),
            latest: latest_pane,
            network: network_pane,
            build,
        };
        let stage = Self {
            frame: Frame::new(parts),
            verses,
            bodies,
            picture,
            logo,
            network,
            latest,
            live: live.clone(),
            step: Cell::default(),
            is_closed: Cell::default(),
        };
        if picture_of.is_none() {
            stage.without_side();
        }
        stage
    }

    pub fn is_for(&self, live: &Live) -> bool {
        self.live.is(live)
    }

    pub fn is_closed(&self) -> bool {
        self.is_closed.get()
    }

    pub fn live(&self) -> &Live {
        &self.live
    }

    /// Puts something else in the place of what was known about a step.
    pub fn say_instead(&self, step: usize, parts: &[gtk::Widget]) {
        let body = self.verses.body(step);
        clear(body);
        parts.iter().for_each(|part| body.append(part));
        self.verses.renew(step);
    }

    /// The last line, once everything is done, and what there is to say about that. What is known at a glance stands
    /// below the logo.
    pub fn close(&self, text: &str, parts: &[gtk::Widget], glance: Option<Pane>) {
        self.is_closed.set(true);
        self.verses.close(text);
        self.say_instead(self.bodies.len(), parts);
        if let Some(glance) = glance {
            self.frame.imp().glance.replace(Some((glance, self.bodies.len())));
            self.frame.hang();
        }
        self.draw(&self.live.lock());
        self.frame.fit(false, false);
    }

    /// Gives the steps the whole width.
    pub fn without_side(&self) {
        self.frame.imp().is_bare.set(true);
        self.frame.fit(false, false);
        self.frame.queue_allocate();
    }

    /// A few words beside the title of the logo.
    pub fn set_about(&self, text: &str) {
        self.picture.set_aside(&label(text, &["mono", "quiet"]));
    }

    /// Runs many times in a second. It only says where everything goes, and touches only what is different.
    pub fn show(&self, state: &State, detail: Detail) {
        let active = state.steps.iter().position(|step| step.state == StepState::Active);
        let before = self.step.replace(active);
        if let Some(body) = before.filter(|_| before != active).and_then(|at| self.bodies.get(at)) {
            body.settle();
        }
        for (at, step) in state.steps.iter().enumerate() {
            let part = (step.state == StepState::Active).then(|| state.step_fraction()).flatten();
            self.verses.tell(at, step.state, part, &note(step));
        }
        let is_detailed = detail == Detail::Detailed;
        let most = match () {
            () if is_detailed && self.frame.is_beside() => None,
            () if narrow() => Some(ROWS.1),
            () => Some(ROWS.0),
        };
        if let Some((step, body)) = active.and_then(|at| Some((&state.steps[at], self.bodies.get(at)?))) {
            body.show(state, step, (detail, most));
        }
        self.draw(state);
        let builds = |step: &Step| step.name == prepare::BUILD;
        let is_loading = state.active_step().is_some_and(builds) && state.to_receive > 0;
        let has_built = || state.steps.iter().any(|step| builds(step) && step.is_begun());
        let is_done = |item: &Item| item.state == ItemState::Done;
        self.frame.fit(is_loading && is_detailed, state.items.iter().any(is_done) && has_built());
        self.latest.show(state);
        self.network.show(state);
        if active.is_none() && !motion::may_play(&self.frame) {
            self.latest.settle();
        }
    }

    fn draw(&self, state: &State) {
        let is_cleaning = state.items.first().is_some_and(|item| item.kind == ItemKind::Delete);
        let mode = match state.active_step().map(|step| &*step.name) {
            None if self.is_closed.get() => Mode::Done,
            _ if is_cleaning => {
                // Without knowing how much there is, it gets smaller and smaller, but never goes completely.
                let gone = state.count(ItemKind::Delete).0 as f64;
                Mode::Melting(state.fraction.unwrap_or(0.8 * gone / (gone + 1000.0)))
            }
            None => Mode::Growing,
            Some(storage::LOOK_AROUND | prepare::COMPARE | prepare::SWITCH) => Mode::Shining,
            Some(prepare::PASSWORD) => Mode::Done,
            Some(prepare::BUILD) if !state.items.is_empty() => Mode::Growing,
            Some(_) => Mode::Looking,
        };
        if mode == Mode::Growing {
            self.logo.show(&state.items);
        }
        self.logo.set_mode(mode);
    }
}

/// What the logo stands for in a job with these steps. A job that has nothing to do with packages has no logo.
fn picture_of(steps: &[&str]) -> Option<&'static str> {
    let has = |step: &str| steps.contains(&step);
    match () {
        () if has(prepare::COMPARE) => Some("New system"),
        () if has(prepare::BUILD) => Some("Your programs"),
        () if has(prepare::PASSWORD) && has(prepare::SWITCH) => Some("System"),
        () if has(storage::DELETE) || has(storage::LINK) || has(storage::REMOVE) => Some("Store"),
        () => None,
    }
}

/// What stands behind the title of a step: what came out of it, and how long it took.
fn note(step: &Step) -> String {
    let whole = step.time().filter(|time| time.as_secs() > 0).map(words::took);
    match step.state {
        StepState::Waiting => String::new(),
        StepState::Skipped => "Not needed".into(),
        StepState::Active | StepState::Failed => whole.unwrap_or_default(),
        StepState::Done => {
            let result = Some(step.result.clone()).filter(|result| !result.is_empty());
            result.into_iter().chain(step.took.map(words::took)).collect::<Vec<_>>().join(", ")
        }
    }
}

impl Body {
    fn new(name: &str, place: &gtk::Box) -> Self {
        match name {
            prepare::LOOK_UP => Self::Sources(Sources::new(place)),
            prepare::BUILD => Self::Load(Box::new(Load::new(place))),
            _ => Self::Counting(Counting::new(name, place)),
        }
    }

    fn show(&self, state: &State, step: &Step, (detail, most): (Detail, Option<usize>)) {
        match self {
            Self::Sources(sources) => sources.show(state, step),
            Self::Load(load) => load.show(state, detail, most),
            Self::Counting(counting) => counting.show(state, step),
        }
    }

    /// Nobody will ask it again, so it says at once what it was going to say.
    fn settle(&self) {
        match self {
            Self::Sources(sources) => sources.settle(),
            Self::Load(load) => load.settle(),
            Self::Counting(counting) => counting.settle(),
        }
    }
}

/// What is on the page. Without a side, the last two panes belong into the step that builds.
struct Parts {
    verses: Verses,
    picture: Pane,
    latest: Pane,
    network: Pane,
    build: Option<usize>,
}

impl Parts {
    /// Where the pane with the packages in progress begins, whatever happens right now.
    fn level(&self, width: i32) -> Option<i32> {
        let step = self.build?;
        let (body, above) = (self.verses.body(step), self.verses.above(step));
        let front = body.first_child()?.measure(Orientation::Vertical, width).1;
        Some(above + front + body.spacing())
    }
}

mod imp {
    use super::*;

    /// The steps, and the pictures beside them where there is room for that.
    #[derive(Default)]
    pub struct Frame {
        pub(super) parts: OnceCell<Parts>,
        pub(super) is_bare: Cell<bool>,
        /// What there is to know at a glance at the end, and the step it belongs to without a side.
        pub(super) glance: RefCell<Option<(Pane, usize)>>,
        pub(super) has_network: Cell<bool>,
        /// How far the network has come in. It takes its room from what is above it.
        pub(super) network: Spring,
        /// The same for what is done, once there is something. That has its room from the start.
        pub(super) latest: RefCell<Option<Entrance>>,
        pub(super) motor: OnceCell<Motor<super::Frame>>,
        /// Whether there is a side. Nobody knows before the page has a width.
        pub(super) is_beside: Cell<Option<bool>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Frame {
        const NAME: &'static str = "NixManagerStage";
        type Type = super::Frame;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Frame {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Frame {
        fn measure(&self, orientation: Orientation, _: i32) -> (i32, i32, i32, i32) {
            // It takes the room there is, whatever is in it.
            if orientation == Orientation::Horizontal {
                (px(200.0), px(900.0), -1, -1)
            } else {
                (px(160.0), px(560.0), -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let is_beside = width >= px(BESIDE);
            if self.is_beside.replace(Some(is_beside)) != Some(is_beside) {
                // Later, because nothing can get another place while places are given out.
                let frame = self.obj().downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(frame) = frame.upgrade() {
                        frame.hang();
                    }
                });
            }
            if let Some(parts) = self.parts.get() {
                self.arrange(parts, width, height);
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let frame = self.obj();
            let latest = self.parts.get().map(|parts| parts.latest.clone().upcast::<gtk::Widget>());
            for child in successors(frame.first_child(), WidgetExt::next_sibling) {
                match &*self.latest.borrow() {
                    Some(way) if Some(&child) == latest.as_ref() => {
                        let below = way.away() * DOWN * f64::from(pxf(1.0));
                        moved(&*frame, snapshot, (0.0, below), way.light(), |snapshot| {
                            frame.snapshot_child(&child, snapshot);
                        });
                    }
                    _ => frame.snapshot_child(&child, snapshot),
                }
            }
        }
    }

    impl Frame {
        pub(super) fn network_goal(&self) -> f64 {
            f64::from(u8::from(self.has_network.get()))
        }

        fn arrange(&self, parts: &Parts, width: i32, height: i32) {
            let place = |widget: &gtk::Widget, x: i32, y: i32, width: i32, height: i32| {
                // Asked first, as GTK wants it.
                let (least, ..) = widget.measure(Orientation::Horizontal, -1);
                widget.size_allocate(&gtk::Allocation::new(x, y, width.max(least), height), -1);
            };
            let has_side = self.is_beside.get() == Some(true) && !self.is_bare.get();
            parts.picture.set_child_visible(has_side);
            if !has_side {
                return place(parts.verses.upcast_ref(), 0, 0, width, height);
            }
            let gap = px(GAP);
            let side = ((width as f32 * SIDE) as i32).clamp(px(SIDES.0), px(SIDES.1));
            let left = width - side;
            place(parts.verses.upcast_ref(), 0, 0, left - gap, height);
            let wanted = |pane: &Pane| pane.measure(Orientation::Vertical, side).1;
            let logo = wanted(&parts.picture).min((height as f32 * LOGO) as i32);
            // Two panes side by side that nearly begin at the same height would look like a mistake.
            let level = parts.level(left - gap).map(|level| level - gap);
            let logo = level.filter(|level| level.abs_diff(logo) < logo as u32 / 4).unwrap_or(logo);
            place(parts.picture.upcast_ref(), left, 0, side, logo);
            let is_here = |pane: &Pane| pane.parent().as_ref() == Some(self.obj().upcast_ref());
            let (come, mut end) = (self.network.at(), height);
            if is_here(&parts.network) {
                parts.network.set_child_visible(come > 0.01);
                let own = wanted(&parts.network);
                let share = motion::whole(&*self.obj(), f64::from(own + gap) * come) as i32;
                place(parts.network.upcast_ref(), left, height - share + gap, side, own);
                end -= share;
            }
            if let Some((glance, _)) = self.glance.borrow().as_ref().filter(|(glance, _)| is_here(glance)) {
                place(glance.upcast_ref(), left, logo + gap, side, wanted(glance));
            }
            if is_here(&parts.latest) {
                let top = logo + gap;
                let least = parts.latest.measure(Orientation::Vertical, side).0;
                parts.latest.set_child_visible(end - top >= least);
                place(parts.latest.upcast_ref(), left, top, side, (end - top).max(least));
            }
        }
    }
}

glib::wrapper! {
    pub struct Frame(ObjectSubclass<imp::Frame>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Frame {
    fn new(parts: Parts) -> Self {
        let frame: Self = glib::Object::builder().property("vexpand", true).property("hexpand", true).build();
        frame.set_overflow(gtk::Overflow::Hidden);
        parts.verses.set_parent(&frame);
        parts.picture.set_parent(&frame);
        let _ = frame.imp().parts.set(parts);
        let _ = frame.imp().motor.set(Motor::new(&frame, Self::move_on));
        frame
    }

    fn is_beside(&self) -> bool {
        self.imp().is_beside.get() == Some(true)
    }

    /// Gives the panes that can stand in two places the one for this width.
    fn hang(&self) {
        let Some(parts) = self.imp().parts.get() else { return };
        let glance = self.imp().glance.borrow().clone();
        for pane in [Some(&parts.latest), Some(&parts.network), glance.as_ref().map(|(pane, _)| pane)] {
            let Some(pane) = pane else { continue };
            if pane.parent().is_some() {
                pane.unparent();
            }
            if self.is_beside() {
                pane.set_parent(self);
            }
        }
        if !self.is_beside() {
            if let Some(step) = parts.build {
                let body = parts.verses.body(step);
                body.append(&parts.latest);
                body.append(&parts.network);
            }
            if let Some((pane, step)) = &glance {
                // The last part takes the room that is left, so everything else stands above it.
                let body = parts.verses.body(*step);
                let before = body.last_child().and_then(|last| last.prev_sibling());
                body.insert_child_after(pane, before.as_ref());
            }
        }
        self.queue_resize();
    }

    /// Says which of the panes belong to what happens now. Without a side they are parts of a step, which brings them in.
    fn fit(&self, has_network: bool, has_latest: bool) {
        let own = self.imp();
        let Some(parts) = own.parts.get() else { return };
        parts.latest.set_visible(has_latest);
        // In the side it goes with its spring.
        parts.network.set_visible(has_network || self.is_beside() && own.network.at() > 0.0);
        let had_network = own.has_network.replace(has_network);
        let had_latest = own.latest.borrow().is_some();
        if had_latest != has_latest {
            own.latest.replace(has_latest.then(|| Entrance::after(LATER)));
        }
        if had_network == has_network && had_latest == has_latest {
            return;
        }
        if motion::may_play(self) && self.is_beside() {
            own.motor.get().inspect(|motor| motor.wake());
        } else {
            own.network.jump(own.network_goal());
            own.latest.borrow().as_ref().inspect(|way| way.end());
            self.queue_allocate();
        }
    }

    fn move_on(&self, seconds: f64) -> bool {
        let own = self.imp();
        let (goal, before) = (own.network_goal(), own.network.at());
        let slides = own.network.step(goal, seconds, 170.0, 0.28);
        if own.network.at() != before {
            self.queue_allocate();
        }
        let way = own.latest.borrow();
        let way = way.as_ref().filter(|way| !way.is_over());
        let comes = way.is_some_and(|way| way.step(seconds));
        if way.is_some() {
            self.queue_draw();
        }
        slides || comes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_logo_says_what_it_stands_for() {
        let of = |steps: &[(&'static str, &str)]| {
            picture_of(&steps.iter().map(|(name, _)| *name).collect::<Vec<_>>())
        };
        assert_eq!(of(&crate::engine::profiles::STEPS), Some("Your programs"));
        assert_eq!(of(&prepare::SWITCH_STEPS), Some("System"));
        assert_eq!(of(&storage::CLEAN_STEPS), Some("Store"));
        assert_eq!(of(&storage::REMOVE_STEPS), Some("Store"));
        assert_eq!(of(&[("Get", "download")]), None);
    }

    #[test]
    fn every_step_says_its_time_in_the_same_way() {
        let step = |state: StepState, result: &str, took: u64| {
            let mut step = Step::default();
            (step.state, step.result, step.took) = (state, result.into(), Some(Duration::from_millis(took)));
            note(&step)
        };
        assert_eq!(step(StepState::Done, "4,118 files", 7200), "4,118 files, 7 s");
        assert_eq!(step(StepState::Done, "", 300), "under 1 s");
        assert_eq!(step(StepState::Failed, "", 65_000), "1 min 05 s");
        assert_eq!(
            (step(StepState::Active, "", 300), step(StepState::Active, "", 1300)),
            ("".into(), "1 s".into())
        );
        assert_eq!(
            (step(StepState::Waiting, "", 0), step(StepState::Skipped, "", 0)),
            ("".into(), "Not needed".into())
        );
    }
}
