//! The bar below the pages. It has the same height everywhere and stays the same widget, while each page says with a
//! `Bar` what stands in it.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use gtk::{Align, glib, prelude::*};

use super::{
    App, style,
    widgets::{clear, column, icon, label, leave, line, px, set_class, set_text},
};

/// How long a button says what it has done.
const ANSWER: Duration = Duration::from_millis(1400);

/// What stands in the bar: on the left what it is about, on the right what can be done.
#[derive(Clone, Default)]
pub struct Bar {
    title: String,
    detail: String,
    between: Option<gtk::Widget>,
    actions: Vec<Action>,
    part: Option<f64>,
}

/// One button in the bar.
#[derive(Clone)]
pub struct Action {
    symbol: &'static str,
    text: String,
    short: String,
    hint: String,
    kind: Kind,
    is_ready: bool,
    is_busy: bool,
    run: Rc<dyn Fn()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Quiet,
    Best,
}

impl Bar {
    pub fn new(title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self { title: title.into(), detail: detail.into(), ..Self::default() }
    }

    /// Something of the page itself between the words and the buttons. It stays for as long as it is the same widget.
    pub fn with(self, widget: &impl IsA<gtk::Widget>) -> Self {
        Self { between: Some(widget.clone().upcast()), ..self }
    }

    /// How far something is, as a thin line along the upper edge.
    pub fn part(self, part: f64) -> Self {
        Self { part: Some(part), ..self }
    }

    /// Adds a button. The best one comes last.
    pub fn action(mut self, action: Action) -> Self {
        self.actions.push(action);
        self
    }

    /// Whether somebody would see the same.
    fn looks_like(&self, other: &Self) -> bool {
        let words = |bar: &Self| (bar.title.clone(), bar.detail.clone(), bar.between.clone());
        let actions = |bar: &Self| bar.actions.len();
        words(self) == words(other)
            && actions(self) == actions(other)
            && self.actions.iter().zip(&other.actions).all(|(one, other)| one.looks() == other.looks())
    }
}

impl Action {
    /// Without a symbol, the button has only its text.
    pub fn new(symbol: &'static str, text: impl Into<String>, run: impl Fn() + 'static) -> Self {
        let text = text.into();
        Self {
            symbol,
            short: text.clone(),
            text,
            hint: String::new(),
            kind: Kind::Plain,
            is_ready: true,
            is_busy: false,
            run: Rc::new(run),
        }
    }

    /// The one thing that most people come for. A page has at most one of these.
    pub fn best(self) -> Self {
        Self { kind: Kind::Best, ..self }
    }

    /// Something that is good to have and should not ask for attention.
    pub fn quiet(self) -> Self {
        Self { kind: Kind::Quiet, ..self }
    }

    /// Whether it can be used right now.
    pub fn ready(self, is_ready: bool) -> Self {
        Self { is_ready, ..self }
    }

    pub fn is_ready(&self) -> bool {
        self.is_ready
    }

    /// Whether it is at work right now. Its symbol turns, and nobody can press it again.
    pub fn busy(self, is_busy: bool) -> Self {
        Self { is_busy, is_ready: self.is_ready && !is_busy, ..self }
    }

    /// What it says in a window without room for all of the words. Without any, only the symbol stays.
    pub fn short(self, text: impl Into<String>) -> Self {
        Self { short: text.into(), ..self }
    }

    pub fn hint(self, text: impl Into<String>) -> Self {
        Self { hint: text.into(), ..self }
    }

    fn looks(&self) -> (&str, &str, &str, &str, Kind, bool, bool) {
        (self.symbol, &self.text, &self.short, &self.hint, self.kind, self.is_ready, self.is_busy)
    }
}

/// A button that can become another one without going away.
struct Button {
    widget: gtk::Button,
    symbol: gtk::Box,
    text: gtk::Label,
    shows: RefCell<Action>,
    is_short: Cell<bool>,
    /// The end of what it says about itself right now.
    answer: RefCell<Option<glib::SourceId>>,
}

impl Button {
    /// Remembers in `pressed` which button was used last.
    fn new(pressed: &Rc<RefCell<Weak<Self>>>) -> Rc<Self> {
        let (content, symbol, text) = (line(8.0), line(0.0), gtk::Label::new(None));
        content.set_halign(Align::Center);
        content.append(&symbol);
        content.append(&text);
        let widget = gtk::Button::builder().child(&content).valign(Align::Center).build();
        let shows = RefCell::new(Action::new("", "", || {}));
        let (is_short, answer) = (Cell::default(), RefCell::default());
        let button = Rc::new(Self { widget, symbol, text, shows, is_short, answer });
        let (own, pressed) = (Rc::downgrade(&button), Rc::clone(pressed));
        button.widget.connect_clicked(move |_| {
            pressed.replace(Weak::clone(&own));
            // Taken out first, because an action may lead to another bar.
            let run = own.upgrade().map(|button| Rc::clone(&button.shows.borrow().run));
            if let Some(run) = run {
                run();
            }
        });
        button
    }

    fn show(&self, action: &Action) {
        let before = self.shows.replace(action.clone());
        if before.text != action.text {
            self.end_answer();
        }
        if before.symbol != action.symbol {
            clear(&self.symbol);
            self.symbol.append(&icon(action.symbol));
        }
        // A button that can be left with its symbol alone still says what it is.
        let hint =
            if action.hint.is_empty() && action.short.is_empty() { &action.text } else { &action.hint };
        self.widget.set_tooltip_text((!hint.is_empty()).then_some(hint));
        self.widget.update_property(&[gtk::accessible::Property::Label(&action.text)]);
        set_class(&self.widget, "turning", action.is_busy);
        set_class(&self.widget, "primary", action.kind == Kind::Best);
        set_class(&self.widget, "ghost", action.kind == Kind::Quiet);
        self.widget.set_sensitive(action.is_ready);
        self.widget.set_visible(true);
    }

    fn set_short(&self, is_short: bool) {
        self.is_short.set(is_short);
        if self.answer.borrow().is_some() {
            return;
        }
        let shows = self.shows.borrow();
        let is_bare = is_short && shows.short.is_empty();
        set_text(&self.text, if is_short { &shows.short } else { &shows.text });
        self.text.set_visible(!is_bare);
        self.symbol.set_visible(!shows.symbol.is_empty() && (is_bare || !is_short));
        set_class(&self.widget, "tight", is_short);
        set_class(&self.widget, "bare", is_bare);
    }

    /// Says something in place of its own words for a moment. It keeps its width, so nothing beside it moves.
    fn answer(self: &Rc<Self>, text: &str) {
        self.end_answer();
        self.widget.set_size_request(self.widget.width(), -1);
        self.symbol.set_visible(false);
        set_text(&self.text, text);
        let button = Rc::downgrade(self);
        let end = glib::timeout_add_local_once(ANSWER, move || {
            if let Some(button) = button.upgrade() {
                button.answer.take();
                button.widget.set_size_request(-1, -1);
                button.set_short(button.is_short.get());
            }
        });
        self.answer.replace(Some(end));
    }

    fn end_answer(&self) {
        if let Some(end) = self.answer.take() {
            end.remove();
            self.widget.set_size_request(-1, -1);
        }
    }
}

/// The widget that shows a `Bar`.
pub struct Dock {
    pub widget: gtk::Overlay,
    row: gtk::Box,
    /// What the window itself has in front of the words of a page.
    front: gtk::Widget,
    part: gtk::ProgressBar,
    words: gtk::Box,
    title: gtk::Label,
    detail: gtk::Label,
    between: gtk::Box,
    place: gtk::Box,
    /// The last one of a page comes first, so that the best stays the same button.
    buttons: RefCell<Vec<Rc<Button>>>,
    /// The one that was used last.
    pressed: Rc<RefCell<Weak<Button>>>,
    shows: RefCell<Bar>,
}

impl Dock {
    pub fn new(front: &impl IsA<gtk::Widget>) -> Self {
        let row = line(10.0);
        row.add_css_class("dock");
        row.set_widget_name("bar");
        let (words, between, place) = (column(0.0), line(0.0), line(10.0));
        let (title, detail) = (label("", &["heading"]), label("", &["caption"]));
        words.set_hexpand(true);
        words.set_valign(Align::Center);
        words.append(&title);
        words.append(&detail);
        let front: gtk::Widget = front.clone().upcast();
        row.append(&front);
        for part in [&words, &between, &place] {
            row.append(part);
        }
        between.set_visible(false);
        let part =
            gtk::ProgressBar::builder().css_classes(["edge"]).valign(Align::Start).visible(false).build();
        let widget = gtk::Overlay::builder().child(&row).build();
        widget.add_overlay(&part);
        Self {
            widget,
            row,
            front,
            part,
            words,
            title,
            detail,
            between,
            place,
            buttons: RefCell::default(),
            pressed: Rc::default(),
            shows: RefCell::default(),
        }
    }

    /// Changes only what is different.
    pub fn show(&self, bar: Bar) {
        let before = self.shows.replace(bar);
        let bar = self.shows.borrow();
        self.part.set_visible(bar.part.is_some());
        self.part.set_fraction(bar.part.unwrap_or_default().max(0.01));
        if before.looks_like(&bar) {
            for (button, action) in self.buttons.borrow().iter().zip(bar.actions.iter().rev()) {
                button.shows.replace(action.clone());
            }
            return;
        }
        set_text(&self.title, &bar.title);
        set_text(&self.detail, &bar.detail);
        self.detail.set_visible(!bar.detail.is_empty());
        if before.between != bar.between {
            clear(&self.between);
            if let Some(widget) = &bar.between {
                leave(widget);
                self.between.append(widget);
            }
            self.between.set_visible(bar.between.is_some());
        }
        let mut buttons = self.buttons.borrow_mut();
        while buttons.len() < bar.actions.len() {
            let button = Button::new(&self.pressed);
            self.place.prepend(&button.widget);
            buttons.push(button);
        }
        for (at, button) in buttons.iter().enumerate() {
            match bar.actions.iter().rev().nth(at) {
                Some(action) => button.show(action),
                None => button.widget.set_visible(false),
            }
        }
        drop(buttons);
        self.fit();
    }

    /// Gives the keyboard to the last button, which is the one that nobody regrets.
    pub fn take_keyboard(&self) {
        if let Some(button) = self.buttons.borrow().first() {
            button.widget.grab_focus();
        }
    }

    /// Buttons lose their symbols and some of their words before the text on the left has too little room. This has to
    /// be asked again whenever the window has another width.
    pub fn fit(&self) {
        let buttons = self.buttons.borrow();
        let buttons = || buttons.iter().filter(|button| button.widget.is_visible());
        buttons().for_each(|button| button.set_short(false));
        let wanted = |widget: &gtk::Widget| widget.measure(gtk::Orientation::Horizontal, -1).1;
        let words = wanted(self.title.upcast_ref()).max(wanted(self.detail.upcast_ref()));
        let others = || -> i32 {
            let others = [&self.front, self.between.upcast_ref(), self.place.upcast_ref()];
            let others = others.into_iter().filter(|part| part.is_visible());
            others.map(|part| wanted(part) + self.row.spacing()).sum()
        };
        let width = self.row.width();
        let is_tight = width > 0 && others() + words.min(px(style::WORDS)) > width;
        if is_tight {
            buttons().for_each(|button| button.set_short(true));
        }
        // A few letters of a sentence say nothing.
        let has_words = !is_tight || others() + words.min(px(style::WORDS) / 2) <= width;
        self.words.set_opacity(f64::from(u8::from(has_words)));
    }
}

impl App {
    /// Says that something has worked on the button that somebody has just used for it, such as "Copied".
    pub(super) fn answer(&self, text: &str) {
        if let Some(view) = &*self.view.borrow()
            && let Some(button) = view.dock.pressed.borrow().upgrade()
        {
            button.answer(text);
        }
    }
}
