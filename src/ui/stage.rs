//! What a job shows while it runs: its steps with everything about the one that runs, and beside them the logo that grows
//! with the packages and how fast they arrive.

use std::cell::{Cell, OnceCell};

use gtk::{Orientation, glib, prelude::*, subclass::prelude::*};

use super::{
    counting::Counting,
    latest::Latest,
    load::Load,
    logo::{Logo, Mode},
    look, motion,
    motion::Spring,
    network::Network,
    numbers::Beat,
    pane::Pane,
    sources::Sources,
    style::GAP,
    verses::Verses,
    widgets::{clear, label, px},
};
use crate::{
    config::Detail,
    engine::{
        live::{ItemKind, Live, State, Step, StepState},
        nixlog::duration,
        prepare, storage,
    },
};

/// The side with the logo: from this width on it stands beside the steps, as this part of the width.
const BESIDE: f32 = 700.0;
const SIDE: f32 = 0.36;
const SIDES: (f32, f32) = (290.0, 500.0);
/// Otherwise it is a band above them, where so much height is left for the steps.
const TALL: f32 = 620.0;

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
    beat: Beat,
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
        let title = match () {
            () if titles.contains(&prepare::BUILD) => "New system",
            () if titles.contains(&prepare::SWITCH) => "System",
            () => "Store",
        };
        let (picture, logo) = (Pane::new(title), Logo::new());
        logo.set_vexpand(true);
        picture.add_row(&logo);
        let (network, latest) = (Network::new(), Latest::new());
        let frame = Frame::new(verses.upcast_ref(), &picture, &latest.pane, &network.pane);
        Self {
            frame,
            verses,
            bodies,
            picture,
            logo,
            network,
            latest,
            live: live.clone(),
            beat: Beat::default(),
            step: Cell::default(),
            is_closed: Cell::default(),
        }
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

    /// The last line, once everything is done, and what there is to say about that.
    pub fn close(&self, text: &str, parts: &[gtk::Widget]) {
        self.is_closed.set(true);
        self.verses.close(text);
        self.say_instead(self.bodies.len(), parts);
        self.draw(&self.live.lock());
        self.frame.fit(false, false);
    }

    pub fn without_picture(&self) {
        self.frame.hide_pictures();
    }

    /// A few words beside the title of the logo.
    pub fn set_about(&self, text: &str) {
        self.picture.set_aside(&label(text, &["mono", "quiet"]));
    }

    /// Runs many times in a second, so it only touches what is different.
    pub fn show(&self, state: &State, detail: Detail) {
        let active = state.steps.iter().position(|step| step.state == StepState::Active);
        let reads = self.beat.is_due(self.step.replace(active) != active);
        for (at, step) in state.steps.iter().enumerate() {
            let part = (step.state == StepState::Active).then(|| state.step_fraction()).flatten();
            self.verses.tell(at, step.state, part, &note(step));
        }
        if let Some((step, body)) = active.and_then(|at| Some((&state.steps[at], self.bodies.get(at)?))) {
            body.show(state, step, detail, reads);
        }
        self.draw(state);
        let builds = |step: &Step| step.name == prepare::BUILD;
        let is_loading = state.active_step().is_some_and(builds) && state.to_receive > 0;
        let is_detailed = detail == Detail::Detailed;
        // There is nothing to say about the last packages before the first one is on its way.
        let has_items =
            !state.items.is_empty() && state.steps.iter().any(|step| builds(step) && step.is_begun());
        self.frame.fit(is_loading, is_detailed && has_items);
        self.latest.show(state, reads);
        if reads {
            self.network.show(state, is_detailed);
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

/// What stands beside the title of a step.
fn note(step: &Step) -> String {
    let time = step.time().filter(|time| time.as_secs() > 0).map(duration);
    match step.state {
        StepState::Waiting => String::new(),
        StepState::Skipped => "Not needed".into(),
        StepState::Active => time.unwrap_or_default(),
        StepState::Failed => time.map(|time| format!("Stopped after {time}")).unwrap_or_default(),
        StepState::Done => match time {
            Some(time) if !step.result.is_empty() => format!("{}, {time}", step.result),
            Some(time) => time,
            None => step.result.clone(),
        },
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

    fn show(&self, state: &State, step: &Step, detail: Detail, reads: bool) {
        match self {
            Self::Sources(sources) => sources.show(state, step, reads),
            Self::Load(load) => load.show(state, detail, reads),
            Self::Counting(counting) => counting.show(state, step, reads),
        }
    }
}

mod imp {
    use super::*;

    pub(super) struct Parts {
        pub(super) verses: gtk::Widget,
        pub(super) picture: gtk::Widget,
        pub(super) latest: gtk::Widget,
        pub(super) network: gtk::Widget,
    }

    /// The steps with the pictures beside them, or above them where there is no room for that.
    #[derive(Default)]
    pub struct Frame {
        pub(super) parts: OnceCell<Parts>,
        pub(super) is_bare: Cell<bool>,
        pub(super) has_latest: Cell<bool>,
        pub(super) has_network: Cell<bool>,
        /// How far the network has come in.
        pub(super) network: Spring,
        pub(super) moves: Cell<bool>,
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
            if let Some(parts) = self.parts.get() {
                self.arrange(parts, width, height);
            }
        }
    }

    impl Frame {
        fn arrange(&self, parts: &Parts, width: i32, height: i32) {
            let gap = px(GAP);
            let place = |widget: &gtk::Widget, x: i32, y: i32, width: i32, height: i32| {
                // Asked first, as GTK wants it.
                let (least, ..) = widget.measure(Orientation::Horizontal, -1);
                widget.size_allocate(&gtk::Allocation::new(x, y, width.max(least), height), -1);
            };
            let is_beside = width >= px(BESIDE);
            let band = if is_beside { 0 } else { parts.picture.measure(Orientation::Vertical, width / 2).0 };
            let has_pictures = !self.is_bare.get() && (is_beside || height - band >= px(TALL));
            let come = self.network.at();
            let has_network = has_pictures && come > 0.01;
            let has_latest = has_pictures && is_beside && self.has_latest.get() && height >= px(TALL);
            parts.picture.set_child_visible(has_pictures);
            parts.network.set_child_visible(has_network);
            parts.latest.set_child_visible(has_latest);
            if !has_pictures {
                place(&parts.verses, 0, 0, width, height);
                return;
            }
            if !is_beside {
                // Both share the band, once there is something to say about the network.
                let half = (width - gap) / 2;
                let share = motion::whole(&*self.obj(), f64::from(half + gap) * come) as i32;
                place(&parts.picture, 0, 0, width - share, band);
                if has_network {
                    place(&parts.network, width - share + gap, 0, half, band);
                }
                place(&parts.verses, 0, band + gap, width, height - band - gap);
                return;
            }
            let side = ((width as f32 * SIDE) as i32).clamp(px(SIDES.0), px(SIDES.1));
            let left = width - side;
            place(&parts.verses, 0, 0, left - gap, height);
            let tall = |widget: &gtk::Widget| widget.measure(Orientation::Vertical, side).1;
            let mut end = height;
            if has_network {
                let own = tall(&parts.network);
                let share = motion::whole(&*self.obj(), f64::from(own + gap) * come) as i32;
                place(&parts.network, left, height - share + gap, side, own);
                end -= share;
            }
            if has_latest {
                let own = tall(&parts.latest);
                place(&parts.latest, left, end - own, side, own);
                end -= own + gap;
            }
            place(&parts.picture, left, 0, side, end);
        }
    }
}

glib::wrapper! {
    pub struct Frame(ObjectSubclass<imp::Frame>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Frame {
    fn new(verses: &gtk::Widget, picture: &Pane, latest: &Pane, network: &Pane) -> Self {
        let frame: Self = glib::Object::builder().property("vexpand", true).property("hexpand", true).build();
        frame.set_overflow(gtk::Overflow::Hidden);
        let parts = imp::Parts {
            verses: verses.clone(),
            picture: picture.clone().upcast(),
            latest: latest.clone().upcast(),
            network: network.clone().upcast(),
        };
        for part in [&parts.verses, &parts.picture, &parts.latest, &parts.network] {
            part.set_parent(&frame);
        }
        let _ = frame.imp().parts.set(parts);
        frame
    }

    fn hide_pictures(&self) {
        self.imp().is_bare.set(true);
        self.queue_allocate();
    }

    /// Says which of the pictures belong to what happens now.
    fn fit(&self, has_network: bool, has_latest: bool) {
        let own = self.imp();
        if own.has_latest.replace(has_latest) != has_latest {
            self.queue_allocate();
        }
        if own.has_network.replace(has_network) == has_network || own.moves.replace(true) {
            return;
        }
        let goal = |own: &imp::Frame| f64::from(u8::from(own.has_network.get()));
        if !look().animations || !self.is_mapped() {
            own.moves.set(false);
            own.network.jump(goal(own));
            self.queue_allocate();
            return;
        }
        motion::run(self, move |frame, seconds| {
            let own = frame.imp();
            let moves = own.network.step(goal(own), seconds, 170.0, 0.28);
            own.moves.set(moves);
            frame.queue_allocate();
            moves
        });
    }
}
