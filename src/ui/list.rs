//! A long list of rows of one kind. Only what can be seen has widgets, and those are used again.
//!
//! GTK has a `ListView` for that. It cannot fill two columns downwards, knows its rows by position and not by what they
//! are about, and loses the place when they come in another order. All of that is easy as long as every row is equally
//! tall, and here it is.

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

use gtk::{Orientation, gdk, glib, prelude::*, subclass::prelude::*};

use super::widgets::{icon, px, set_class};

/// So many rows above and below what is visible are ready before somebody scrolls to them.
const READY: usize = 32;

/// The widgets of one row, which show another thing whenever the list wants it. All rows of a list are equally tall.
pub trait Row: 'static {
    /// What a row is about.
    type Of: 'static;

    /// What tells one thing from all others. It stays the same when something else about the thing is different.
    fn key(of: &Self::Of) -> &str;

    /// Whether this only says what the rows below it have in common. The mouse and the keyboard pass over it.
    fn is_title(_of: &Self::Of) -> bool {
        false
    }

    /// Whether it is open, for a row that others belong to. The arrow keys, Enter and a click turn it.
    fn opens(_of: &Self::Of) -> Option<bool> {
        None
    }

    /// Whether it belongs to the row above that is open. Both are always in the same column.
    fn is_below(_of: &Self::Of) -> bool {
        false
    }

    fn widget(&self) -> gtk::Widget;

    fn show(&self, of: &Self::Of);
}

/// A list. It is put into a `Pane` as it is and scrolls there.
///
/// Whatever is set, the row at the upper edge stays where it is, or the one under the mouse. While the mouse is
/// inside, no row changes its place with another one.
///
/// With `when_chosen`, one row can be chosen, for a page that says more about it somewhere else. A click and the arrow
/// keys choose, Enter and a double click open.
pub struct List<R: Row> {
    pub widget: Shelf,
    store: Rc<Store<R>>,
    /// Whether the next things are another list, in which nothing has to stay where it was.
    is_other: Cell<bool>,
}

impl<R: Row> List<R> {
    /// `make` builds the widgets of a row. `least` is how wide a row has to be at 100%, before there is a second
    /// column of them.
    pub fn new(least: f32, most_columns: usize, make: impl Fn() -> R + 'static) -> Self {
        let store = Rc::new(Store {
            make: Box::new(make),
            rows: RefCell::default(),
            things: RefCell::default(),
            order: RefCell::default(),
        });
        let widget: Shelf = glib::Object::new();
        let own = widget.imp();
        own.store.set(Rc::clone(&store) as Rc<dyn Things>).ok().expect("a new list has no things yet");
        own.columns.set((least, most_columns.max(1)));
        Self { widget, store, is_other: Cell::default() }
    }

    pub fn set(&self, things: Vec<R::Of>) {
        self.store.set(&self.widget, things, self.is_other.take());
    }

    pub fn is_empty(&self) -> bool {
        self.store.count() == 0
    }

    /// Goes back to the first row, because this is another list now.
    pub fn start(&self) {
        self.is_other.set(true);
        self.widget.scroll_to(0.0);
    }

    /// Brings the chosen row into view, now or as soon as it is in the list.
    pub fn reveal(&self) {
        self.widget.imp().is_sought.set(true);
        self.widget.seek();
    }

    /// Opens the chosen row as with Enter, if it is in the list.
    pub fn open(&self) -> bool {
        self.widget.open()
    }

    /// Takes the keyboard, and chooses the first row if none of them is chosen.
    pub fn enter(&self) {
        self.widget.grab_focus();
        if self.widget.at().is_none() {
            self.widget.move_to(0);
        }
    }

    /// Runs when somebody presses Enter on a row or clicks it twice, or once if rows cannot be chosen.
    pub fn when_opened(&self, open: impl Fn(&R::Of) + 'static) {
        let store = Rc::clone(&self.store);
        self.widget.add_css_class("opening");
        self.widget.imp().open.replace(Some(Rc::new(move |at| {
            if let Some(thing) = at.and_then(|at| store.thing(at)) {
                open(&thing);
            }
        })));
    }

    /// Runs when somebody turns a row, and gets all rows that the list has from then on. For a list that knows on its own
    /// which of them are open.
    pub fn when_turned(&self, turn: impl Fn(&R::Of) -> Vec<R::Of> + 'static) {
        let (store, widget) = (Rc::clone(&self.store), self.widget.downgrade());
        self.when_opened(move |thing| {
            let things = turn(thing);
            widget.upgrade().inspect(|widget| store.set(widget, things, false));
        });
    }

    /// A click also opens, for a page where what is chosen can be behind a tab. The arrow keys still only choose.
    pub fn open_at_once(&self) {
        self.widget.imp().opens_at_once.set(true);
    }

    /// Lets somebody choose a row, and runs when that is another one. It gets `None` once when what is chosen is not in
    /// the list any more, so that the page can say so: the list never chooses something else on its own. If it comes back,
    /// its row is marked again.
    pub fn when_chosen(&self, choose: impl Fn(Option<&R::Of>) + 'static) {
        let store = Rc::clone(&self.store);
        self.widget.add_css_class("choosing");
        self.widget.imp().choose.replace(Some(Rc::new(move |at| {
            choose(at.and_then(|at| store.thing(at)).as_deref());
        })));
    }

    /// Chooses what has this key and brings it into view, now or as soon as it is in the list. `when_chosen` does not
    /// run for that. Nothing happens if it is chosen already, so a page can say this on every update.
    pub fn choose(&self, key: Option<&str>) {
        let own = self.widget.imp();
        if own.cursor.borrow().as_deref() == key {
            return;
        }
        own.cursor.replace(key.map(str::to_string));
        own.is_sought.set(key.is_some());
        own.is_here.set(self.widget.at().is_some());
        own.mark();
        self.widget.seek();
    }
}

struct Store<R: Row> {
    make: Box<dyn Fn() -> R>,
    rows: RefCell<Vec<R>>,
    things: RefCell<Vec<Rc<R::Of>>>,
    /// Where each place in the list finds its thing.
    order: RefCell<Vec<usize>>,
}

impl<R: Row> Store<R> {
    fn set(&self, widget: &Shelf, things: Vec<R::Of>, is_other: bool) {
        let anchor = widget.anchor();
        let before = (0..self.count()).map(|at| self.key(at)).collect::<Vec<_>>();
        self.things.replace(things.into_iter().map(Rc::new).collect());
        let wanted: Vec<String> =
            self.things.borrow().iter().map(|thing| R::key(thing).to_string()).collect();
        let is_held = !is_other && widget.imp().is_inside.get();
        self.order.replace(if is_held { keep_order(&before, &wanted) } else { (0..wanted.len()).collect() });
        widget.renew(anchor);
    }

    /// Not borrowed, because whoever gets it may give the list something new to show.
    fn thing(&self, at: usize) -> Option<Rc<R::Of>> {
        let place = *self.order.borrow().get(at)?;
        self.things.borrow().get(place).cloned()
    }
}

/// What the widget needs to know about the things, whatever they are.
trait Things {
    fn count(&self) -> usize;
    fn key(&self, at: usize) -> String;
    fn is_title(&self, at: usize) -> bool;
    fn opens(&self, at: usize) -> Option<bool>;
    fn is_below(&self, at: usize) -> bool;
    /// Builds one more row and says what its widget is.
    fn add_row(&self) -> gtk::Widget;
    fn show(&self, row: usize, at: usize);
    /// Puts everything where it belongs, and says whether something was somewhere else.
    fn sort(&self) -> bool;
}

impl<R: Row> Things for Store<R> {
    fn count(&self) -> usize {
        self.order.borrow().len()
    }

    fn key(&self, at: usize) -> String {
        R::key(&self.things.borrow()[self.order.borrow()[at]]).to_string()
    }

    fn is_title(&self, at: usize) -> bool {
        R::is_title(&self.things.borrow()[self.order.borrow()[at]])
    }

    fn opens(&self, at: usize) -> Option<bool> {
        R::opens(&self.things.borrow()[self.order.borrow()[at]])
    }

    fn is_below(&self, at: usize) -> bool {
        R::is_below(&self.things.borrow()[self.order.borrow()[at]])
    }

    fn add_row(&self) -> gtk::Widget {
        let row = (self.make)();
        let widget = row.widget();
        self.rows.borrow_mut().push(row);
        widget
    }

    fn show(&self, row: usize, at: usize) {
        self.rows.borrow()[row].show(&self.things.borrow()[self.order.borrow()[at]]);
    }

    fn sort(&self) -> bool {
        let is_sorted = self.order.borrow().is_sorted();
        self.order.borrow_mut().sort_unstable();
        !is_sorted
    }
}

/// The places of all things without moving those that are there: they keep their order, and new ones come after the one
/// that is before them in the wanted order.
fn keep_order(before: &[String], wanted: &[String]) -> Vec<usize> {
    let places: HashMap<&str, usize> =
        wanted.iter().enumerate().map(|(at, key)| (key.as_str(), at)).collect();
    let known: HashSet<&str> = before.iter().map(String::as_str).collect();
    // New things that follow each of the known ones. Those before all of them come first.
    let mut following: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    let mut last = None;
    for (at, key) in wanted.iter().enumerate() {
        if known.contains(key.as_str()) {
            last = Some(at);
        } else {
            following.entry(last).or_default().push(at);
        }
    }
    let mut order = following.remove(&None).unwrap_or_default();
    for at in before.iter().filter_map(|key| places.get(key.as_str())) {
        order.push(*at);
        order.extend(following.remove(&Some(*at)).unwrap_or_default());
    }
    order
}

/// What happens with the row at this place.
type Act = Rc<dyn Fn(Option<usize>)>;

/// Where every row is. They are read downwards, one column after the other.
#[derive(Clone, Debug, PartialEq)]
struct Grid {
    /// The first row of each column, and the end of the last one.
    starts: Vec<usize>,
    /// The size of the whole, the space between two columns, and how tall a row is.
    width: i32,
    gap: i32,
    tall: i32,
}

impl Grid {
    /// All columns are equally long before a row opens. What is below that row makes only its own column longer, so
    /// nothing jumps into another one.
    fn new(
        count: usize,
        width: i32,
        (least, most): (i32, usize),
        gap: i32,
        tall: i32,
        is_below: impl Fn(usize) -> bool,
    ) -> Self {
        let fitting = ((width + gap) / (least + gap).max(1)).max(1) as usize;
        let starts = match fitting.min(most) {
            1 => vec![0, count],
            columns => {
                let own: Vec<usize> = (0..count).filter(|at| !is_below(*at)).collect();
                let each = own.len().div_ceil(columns);
                let start = |column: usize| own.get(column * each).copied().unwrap_or(count);
                (0..columns).map(start).chain([count]).collect()
            }
        };
        Self { starts, width, gap, tall: tall.max(1) }
    }

    fn count(&self) -> usize {
        self.starts[self.columns()]
    }

    fn columns(&self) -> usize {
        self.starts.len() - 1
    }

    /// The rows of a column.
    fn of(&self, column: usize) -> Range<usize> {
        self.starts[column]..self.starts[column + 1]
    }

    /// Rows in the longest column.
    fn rows(&self) -> usize {
        (0..self.columns()).map(|column| self.of(column).len()).max().unwrap_or(0)
    }

    fn height(&self) -> i32 {
        self.rows() as i32 * self.tall
    }

    fn column(&self, at: usize) -> usize {
        self.starts.partition_point(|start| *start <= at).clamp(1, self.columns()) - 1
    }

    fn row(&self, at: usize) -> usize {
        at - self.starts[self.column(at)]
    }

    fn top(&self, at: usize) -> i32 {
        self.row(at) as i32 * self.tall
    }

    /// Where a column begins and ends.
    fn side(&self, column: usize) -> Range<i32> {
        let step = f64::from(self.width + self.gap) / self.columns() as f64;
        let start = (column as f64 * step).round() as i32;
        start..((column + 1) as f64 * step).round() as i32 - self.gap
    }

    /// Everything in these rows, in all columns.
    fn within(&self, rows: Range<usize>) -> impl Iterator<Item = usize> {
        (0..self.columns()).flat_map(move |column| {
            let own = self.of(column);
            (own.start + rows.start).min(own.end)..(own.start + rows.end).min(own.end)
        })
    }

    /// The rows that touch this part of the height.
    fn between(&self, top: i32, bottom: i32) -> Range<usize> {
        (top.max(0) / self.tall) as usize..(bottom.max(0) as usize).div_ceil(self.tall as usize)
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        let column = (0..self.columns()).find(|column| self.side(*column).contains(&x))?;
        self.beside(column, usize::try_from(y.div_euclid(self.tall)).ok()?)
    }

    /// What is in this row of a column.
    fn beside(&self, column: usize, row: usize) -> Option<usize> {
        self.of(column).nth(row)
    }

    /// Where the keyboard goes from here. Titles on the way are passed.
    fn step(&self, at: usize, key: gdk::Key, page: usize, is_title: impl Fn(usize) -> bool) -> Option<usize> {
        let last = self.count().checked_sub(1)?;
        let (column, row) = (self.column(at), self.row(at));
        let to = match key {
            gdk::Key::Up => at.saturating_sub(1),
            gdk::Key::Down => at + 1,
            gdk::Key::Page_Up => at - row.min(page),
            gdk::Key::Page_Down => (at + page).min(self.of(column).end - 1),
            gdk::Key::Home => 0,
            gdk::Key::End => last,
            gdk::Key::Left => self.beside(column.checked_sub(1)?, row)?,
            gdk::Key::Right if column + 1 < self.columns() => self.beside(column + 1, row)?,
            _ => return None,
        }
        .min(last);
        let is_free = |at: &usize| !is_title(*at);
        let (before, after) = (|| (0..=to).rev().find(is_free), || (to..=last).find(is_free));
        if to < at { before().or_else(after) } else { after().or_else(before) }
    }
}

mod imp {
    use super::*;

    struct Slot {
        widget: gtk::Widget,
        /// What it shows.
        key: Option<String>,
        at: usize,
    }

    impl Slot {
        /// Says what kind of row it is.
        fn dress(&self, store: &dyn Things, at: usize) {
            let opens = store.opens(at);
            set_class(&self.widget, "part", store.is_title(at));
            set_class(&self.widget, "opens", opens.is_some());
            set_class(&self.widget, "below", store.is_below(at));
            self.widget.update_state(&[gtk::accessible::State::Expanded(opens)]);
        }
    }

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::Shelf)]
    pub struct Shelf {
        #[property(override_interface = gtk::Scrollable, nullable, get, set = Self::set_horizontal)]
        hadjustment: RefCell<Option<gtk::Adjustment>>,
        #[property(override_interface = gtk::Scrollable, nullable, get, set = Self::set_vertical)]
        pub(super) vadjustment: RefCell<Option<gtk::Adjustment>>,
        #[property(override_interface = gtk::Scrollable, get, set, builder(gtk::ScrollablePolicy::Minimum))]
        hscroll_policy: Cell<gtk::ScrollablePolicy>,
        #[property(override_interface = gtk::Scrollable, get, set, builder(gtk::ScrollablePolicy::Minimum))]
        vscroll_policy: Cell<gtk::ScrollablePolicy>,
        watch: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) store: OnceCell<Rc<dyn Things>>,
        /// The least width of a column at 100%, and how many there are at most.
        pub(super) columns: Cell<(f32, usize)>,
        slots: RefCell<Vec<Slot>>,
        pub(super) open: RefCell<Option<Act>>,
        pub(super) choose: RefCell<Option<Act>>,
        pub(super) opens_at_once: Cell<bool>,
        /// The row that is chosen, or that the keyboard is at.
        pub(super) cursor: RefCell<Option<String>>,
        /// Whether it still has to be brought into view.
        pub(super) is_sought: Cell<bool>,
        /// Whether it is in the list.
        pub(super) is_here: Cell<bool>,
        pub(super) is_inside: Cell<bool>,
        /// Where the mouse is, above the visible part.
        pub(super) mouse: Cell<(i32, i32)>,
    }

    impl Default for Shelf {
        fn default() -> Self {
            Self {
                hadjustment: RefCell::default(),
                vadjustment: RefCell::default(),
                hscroll_policy: Cell::new(gtk::ScrollablePolicy::Minimum),
                vscroll_policy: Cell::new(gtk::ScrollablePolicy::Minimum),
                watch: RefCell::default(),
                store: OnceCell::new(),
                columns: Cell::new((0.0, 1)),
                slots: RefCell::default(),
                open: RefCell::default(),
                choose: RefCell::default(),
                opens_at_once: Cell::default(),
                cursor: RefCell::default(),
                is_sought: Cell::default(),
                is_here: Cell::default(),
                is_inside: Cell::default(),
                mouse: Cell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Shelf {
        const NAME: &'static str = "NixManagerShelf";
        type Type = super::Shelf;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Scrollable,);

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("shelf");
            class.set_accessible_role(gtk::AccessibleRole::List);
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for Shelf {
        fn constructed(&self) {
            self.parent_constructed();
            let shelf = self.obj();
            shelf.set_focusable(true);
            shelf.set_overflow(gtk::Overflow::Hidden);
            shelf.listen();
        }

        fn dispose(&self) {
            self.set_vertical(None);
            for slot in self.slots.take() {
                slot.widget.unparent();
            }
        }
    }

    impl ScrollableImpl for Shelf {}

    impl WidgetImpl for Shelf {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: Orientation, size: i32) -> (i32, i32, i32, i32) {
            let row = self.slots.borrow().first().map(|slot| slot.widget.measure(orientation, -1));
            let (least, wanted, ..) = row.unwrap_or_default();
            if orientation == Orientation::Horizontal {
                return (least, wanted, -1, -1);
            }
            (least, self.grid(size.max(0)).height().max(least), -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let grid = self.grid(width);
            let top = self.fit(&grid, height);
            let seen = grid.between(top, top + height);
            let slots = self.slots.borrow();
            let mut shown = 0;
            for slot in &*slots {
                let is_seen =
                    slot.key.is_some() && slot.at < grid.count() && seen.contains(&grid.row(slot.at));
                slot.widget.set_child_visible(is_seen);
                if is_seen {
                    shown += 1;
                    let side = grid.side(grid.column(slot.at));
                    let (least, ..) = slot.widget.measure(Orientation::Horizontal, -1);
                    let place = gtk::Allocation::new(
                        side.start,
                        grid.top(slot.at) - top,
                        (side.end - side.start).max(least),
                        grid.tall,
                    );
                    slot.widget.size_allocate(&place, -1);
                }
            }
            if shown < grid.within(seen).count() || self.is_sought.get() {
                // More room than ever before. Nothing can be written or moved while the window is being laid out.
                let shelf = self.obj().downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(shelf) = shelf.upgrade() {
                        shelf.imp().fill(false);
                        shelf.seek();
                    }
                });
            }
        }
    }

    impl Shelf {
        fn set_horizontal(&self, adjustment: Option<gtk::Adjustment>) {
            self.hadjustment.replace(adjustment);
        }

        fn set_vertical(&self, adjustment: Option<gtk::Adjustment>) {
            let before = self.vadjustment.replace(adjustment.clone());
            if let (Some(before), Some(watch)) = (before, self.watch.take()) {
                before.disconnect(watch);
            }
            if let Some(adjustment) = adjustment {
                let shelf = self.obj().downgrade();
                let watch = adjustment.connect_value_changed(move |_| {
                    if let Some(shelf) = shelf.upgrade() {
                        shelf.imp().fill(false);
                    }
                });
                self.watch.replace(Some(watch));
            }
        }

        pub(super) fn count(&self) -> usize {
            self.store.get().map_or(0, |store| store.count())
        }

        pub(super) fn grid(&self, width: i32) -> Grid {
            let tall =
                self.slots.borrow().first().map(|slot| slot.widget.measure(Orientation::Vertical, -1).1);
            let (least, most) = self.columns.get();
            let is_below = |at| self.store.get().is_some_and(|store| store.is_below(at));
            Grid::new(self.count(), width, (px(least), most), px(24.0), tall.unwrap_or(1), is_below)
        }

        /// How far down the visible part begins.
        pub(super) fn top(&self) -> i32 {
            self.vadjustment.borrow().as_ref().map_or(0, |adjustment| adjustment.value().round() as i32)
        }

        /// Tells the scroll bar how tall everything is, and says where the visible part begins.
        pub(super) fn fit(&self, grid: &Grid, height: i32) -> i32 {
            // The last row does not touch the frame below it.
            let whole = f64::from((grid.height() + px(12.0)).max(height));
            let adjustment = self.vadjustment.borrow().clone();
            if let Some(adjustment) = adjustment {
                let (step, page) = (f64::from(grid.tall), f64::from(height));
                adjustment.configure(adjustment.value(), 0.0, whole, step, page * 0.9, page);
            }
            self.top()
        }

        /// Gives a widget to everything that is visible or close to it. With `is_new`, all of them are written again.
        pub(super) fn fill(&self, is_new: bool) {
            let (Some(store), shelf) = (self.store.get(), self.obj()) else { return };
            if self.slots.borrow().is_empty() && store.count() > 0 {
                self.add_slot(store);
            }
            let grid = self.grid(shelf.width());
            let (top, height) = (self.top(), shelf.height());
            let seen = grid.between(top, top + height);
            let ready = seen.start.saturating_sub(READY)..seen.end + READY;
            let mut wanted: HashMap<String, usize> =
                grid.within(ready).map(|at| (store.key(at), at)).collect();
            let mut free = Vec::new();
            for (row, slot) in self.slots.borrow_mut().iter_mut().enumerate() {
                match slot.key.as_ref().and_then(|key| wanted.remove(key)) {
                    Some(at) => {
                        if is_new {
                            store.show(row, at);
                            slot.dress(&**store, at);
                        }
                        slot.at = at;
                    }
                    None => {
                        slot.key = None;
                        free.push(row);
                    }
                }
            }
            for (key, at) in wanted {
                let row = free.pop().unwrap_or_else(|| self.add_slot(store));
                store.show(row, at);
                let slot = &mut self.slots.borrow_mut()[row];
                slot.dress(&**store, at);
                #[cfg(debug_assertions)]
                slot.widget.set_widget_name(&format!("row {key}"));
                (slot.key, slot.at) = (Some(key), at);
            }
            self.mark();
            shelf.queue_allocate();
        }

        fn add_slot(&self, store: &Rc<dyn Things>) -> usize {
            let widget = store.add_row();
            widget.set_parent(&*self.obj());
            widget.set_child_visible(false);
            self.slots.borrow_mut().push(Slot { widget, key: None, at: 0 });
            self.slots.borrow().len() - 1
        }

        /// Shows which row is chosen, or where the keyboard is.
        pub(super) fn mark(&self) {
            let cursor = self.cursor.borrow();
            for slot in &*self.slots.borrow() {
                let is_here = cursor.is_some() && slot.key == *cursor;
                set_class(&slot.widget, "chosen", is_here);
                if is_here {
                    self.obj().update_relation(&[gtk::accessible::Relation::ActiveDescendant(
                        slot.widget.upcast_ref(),
                    )]);
                }
            }
        }
    }
}

glib::wrapper! {
    /// The widget of a `List`.
    pub struct Shelf(ObjectSubclass<imp::Shelf>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl Shelf {
    fn listen(&self) {
        let motion = gtk::EventControllerMotion::new();
        let watch = |shelf: &Self| {
            let shelf = shelf.downgrade();
            move |_: &gtk::EventControllerMotion, x: f64, y: f64| {
                if let Some(shelf) = shelf.upgrade() {
                    shelf.imp().is_inside.set(true);
                    shelf.imp().mouse.set((x as i32, y as i32));
                }
            }
        };
        motion.connect_enter(watch(self));
        motion.connect_motion(watch(self));
        let shelf = self.downgrade();
        motion.connect_leave(move |_| {
            if let Some(shelf) = shelf.upgrade() {
                shelf.left();
            }
        });
        self.add_controller(motion);

        let click = gtk::GestureClick::new();
        let shelf = self.downgrade();
        click.connect_released(move |_, times, x, y| {
            let Some(shelf) = shelf.upgrade() else { return };
            let own = shelf.imp();
            let at = own.grid(shelf.width()).at(x as i32, y as i32 + own.top());
            let Some(at) = at.filter(|at| !shelf.is_title(*at)) else { return };
            shelf.grab_focus();
            // A click marks nothing where it does nothing.
            let does_something = |store: &Rc<dyn Things>| store.opens(at).is_some() || store.is_below(at);
            if own.choose.borrow().is_none() && !own.store.get().is_some_and(does_something) {
                return;
            }
            shelf.move_to(at);
            if times == 2 || own.choose.borrow().is_none() || own.opens_at_once.get() {
                shelf.open();
            }
        });
        self.add_controller(click);

        let keys = gtk::EventControllerKey::new();
        let shelf = self.downgrade();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let is_plain =
                !modifiers.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK);
            let is_done =
                shelf.upgrade().filter(|shelf| is_plain && shelf.has_focus()).map(|shelf| shelf.press(key));
            if is_done == Some(true) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        self.add_controller(keys);
    }

    /// The mouse is gone, so everything can go where it belongs.
    fn left(&self) {
        let own = self.imp();
        let anchor = self.anchor();
        own.is_inside.set(false);
        if own.store.get().is_some_and(|store| store.sort()) {
            self.renew(anchor);
        }
    }

    /// Something that has to stay where it is, and how far it is from the upper edge.
    fn anchor(&self) -> Option<(String, i32)> {
        let own = self.imp();
        let (grid, top) = (own.grid(self.width()), own.top());
        let (x, y) = own.mouse.get();
        let pointed = own.is_inside.get().then(|| grid.at(x, y + top)).flatten();
        // At the very beginning, the beginning stays.
        let first =
            || (top > 0).then(|| (top as usize).div_ceil(grid.tall as usize)).filter(|at| *at < grid.count());
        let at = pointed.or_else(first)?;
        Some((own.store.get()?.key(at), grid.top(at) - top))
    }

    /// Everything can be different, only the anchor stays in its place.
    fn renew(&self, anchor: Option<(String, i32)>) {
        let own = self.imp();
        let grid = own.grid(self.width());
        own.fit(&grid, self.height());
        if let Some((at, far)) = anchor.and_then(|(key, far)| Some((self.find(&key)?, far))) {
            self.scroll_to(f64::from(grid.top(at) - far));
        }
        own.fill(true);
        self.queue_resize();
        self.seek();
        let is_here = self.at().is_some();
        if own.is_here.replace(is_here) && !is_here {
            self.tell_choice();
        }
    }

    fn find(&self, key: &str) -> Option<usize> {
        let store = self.imp().store.get()?;
        (0..store.count()).find(|at| store.key(*at) == key)
    }

    fn scroll_to(&self, top: f64) {
        let adjustment = self.imp().vadjustment.borrow().clone();
        if let Some(adjustment) = adjustment {
            adjustment.set_value(top);
        }
    }

    fn is_title(&self, at: usize) -> bool {
        self.imp().store.get().is_some_and(|store| store.is_title(at))
    }

    /// The row that the keyboard is at.
    fn at(&self) -> Option<usize> {
        let cursor = self.imp().cursor.borrow().clone();
        self.find(&cursor?)
    }

    fn move_to(&self, at: usize) {
        let own = self.imp();
        let Some(store) = own.store.get().filter(|store| at < store.count()) else { return };
        let key = Some(store.key(at));
        if own.cursor.replace(key.clone()) != key {
            own.is_here.set(true);
            own.is_sought.set(false);
            own.mark();
            self.tell_choice();
        }
    }

    fn tell_choice(&self) {
        let choose = self.imp().choose.borrow().clone();
        if let Some(choose) = choose {
            choose(self.at());
        }
    }

    /// Brings the chosen row into view if somebody still waits for that.
    fn seek(&self) {
        let own = self.imp();
        if own.is_sought.get()
            && self.height() > 0
            && let Some(at) = self.at()
        {
            own.is_sought.set(false);
            self.reveal(at);
        }
    }

    /// Scrolls no further than it has to. One more row is visible in both directions, because the edges are soft.
    fn reveal(&self, at: usize) {
        let own = self.imp();
        let grid = own.grid(self.width());
        let (row, top) = (grid.top(at), own.top());
        let highest = row + 2 * grid.tall - self.height();
        self.scroll_to(f64::from(top.max(highest).min((row - grid.tall).max(0))));
    }

    fn press(&self, key: gdk::Key) -> bool {
        let own = self.imp();
        if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space) {
            return self.open();
        }
        let grid = own.grid(self.width());
        let page = (self.height() / grid.tall).max(1) as usize;
        let step = |at: usize, key: gdk::Key| grid.step(at, key, page, |at| self.is_title(at));
        let next = match self.at() {
            Some(at) if self.turn(at, key) => return true,
            Some(at) => step(at, key),
            None if matches!(key, gdk::Key::Down | gdk::Key::Up) => step(0, gdk::Key::Home),
            None => None,
        };
        let Some(next) = next else { return false };
        self.move_to(next);
        self.reveal(next);
        true
    }

    /// Opens a row to the right and closes it to the left, which also leads from what is below it back to it.
    fn turn(&self, at: usize, key: gdk::Key) -> bool {
        let Some(store) = self.imp().store.get() else { return false };
        match (key, store.opens(at)) {
            (gdk::Key::Right, Some(false)) | (gdk::Key::Left, Some(true)) => self.open(),
            (gdk::Key::Left, _) if store.is_below(at) => {
                let above = (0..at).rev().find(|at| !store.is_below(*at)).unwrap_or_default();
                self.move_to(above);
                self.reveal(above);
                true
            }
            _ => false,
        }
    }

    fn open(&self) -> bool {
        let open = self.imp().open.borrow().clone();
        match (open, self.at()) {
            (Some(open), at @ Some(_)) => {
                open(at);
                true
            }
            _ => false,
        }
    }
}

/// The arrow at the front of a row that opens.
pub struct Arrow(pub gtk::Box);

impl Arrow {
    pub fn new() -> Self {
        let arrow = gtk::Box::builder().valign(gtk::Align::Center).css_classes(["chevron"]).build();
        arrow.append(&icon("next"));
        Self(arrow)
    }

    /// Its room stays without it, so that all names begin at the same place.
    pub fn show(&self, opens: Option<bool>) {
        self.0.set_opacity(if opens.is_some() { 1.0 } else { 0.0 });
        set_class(&self.0, "down", opens == Some(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<String> {
        text.split_whitespace().map(String::from).collect()
    }

    fn kept(before: &str, wanted: &str) -> String {
        let wanted = keys(wanted);
        let order = keep_order(&keys(before), &wanted);
        order.into_iter().map(|at| wanted[at].clone()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn nothing_changes_places_under_the_mouse() {
        assert_eq!(kept("a b c", "c b a"), "a b c");
        // What is gone is gone, and what is new comes after what is before it.
        assert_eq!(kept("a b c", "c x a"), "a c x");
        assert_eq!(kept("a b", "x y b a"), "x y a b");
        assert_eq!(kept("", "a b"), "a b");
        assert_eq!(kept("a b", ""), "");
    }

    #[test]
    fn columns_are_read_downwards() {
        let grid = Grid::new(7, 210, (100, 3), 10, 20, |_| false);
        assert_eq!((grid.columns(), grid.rows(), grid.height()), (2, 4, 80));
        assert_eq!((grid.side(0), grid.side(1)), (0..100, 110..210));
        assert_eq!((grid.top(3), grid.top(4)), (60, 0));
        assert_eq!(grid.within(2..9).collect::<Vec<_>>(), [2, 3, 6]);
        assert_eq!(
            (grid.at(5, 45), grid.at(115, 45), grid.at(115, 65), grid.at(105, 5)),
            (Some(2), Some(6), None, None)
        );
    }

    #[test]
    fn a_row_that_opens_moves_only_its_own_column() {
        // The second of six rows has three below it.
        let is_below = |at: usize| (2..5).contains(&at);
        let grid = Grid::new(9, 210, (100, 2), 10, 20, is_below);
        assert_eq!((grid.of(0), grid.of(1), grid.rows()), (0..6, 6..9, 6));
        assert_eq!((grid.column(5), grid.row(5)), (0, 5));
        assert_eq!((grid.column(6), grid.top(6), grid.top(7)), (1, 0, 20));
        assert_eq!(grid.within(2..9).collect::<Vec<_>>(), [2, 3, 4, 5, 8]);
        assert_eq!((grid.at(115, 45), grid.at(115, 65)), (Some(8), None));
        let step = |at, key| grid.step(at, key, 9, |_| false);
        assert_eq!((step(1, gdk::Key::Right), step(8, gdk::Key::Left)), (Some(7), Some(2)));
        assert_eq!((step(5, gdk::Key::Right), step(6, gdk::Key::Page_Down)), (None, Some(8)));
        // More columns than there is something for.
        let few = Grid::new(1, 1000, (100, 3), 10, 20, |_| false);
        assert_eq!((few.columns(), few.rows(), few.column(0)), (3, 1, 0));
    }

    #[test]
    fn a_narrow_list_has_one_column() {
        let grid = Grid::new(7, 60, (100, 3), 10, 20, |_| false);
        assert_eq!((grid.columns(), grid.rows()), (1, 7));
        assert_eq!(grid.between(30, 70), 1..4);
        assert_eq!(Grid::new(0, 60, (100, 3), 10, 20, |_| false).height(), 0);
    }

    #[test]
    fn the_keyboard_stays_inside() {
        let grid = Grid::new(7, 210, (100, 3), 10, 20, |_| false);
        let step = |at, key| grid.step(at, key, 2, |_| false);
        assert_eq!((step(0, gdk::Key::Up), step(6, gdk::Key::Down)), (Some(0), Some(6)));
        assert_eq!(
            (step(1, gdk::Key::Right), step(3, gdk::Key::Right), step(5, gdk::Key::Left)),
            (Some(5), None, Some(1))
        );
        assert_eq!((step(0, gdk::Key::Page_Down), step(4, gdk::Key::Page_Down)), (Some(2), Some(6)));
        assert_eq!((step(3, gdk::Key::Home), step(3, gdk::Key::End)), (Some(0), Some(6)));
        assert_eq!(
            Grid::new(0, 210, (100, 3), 10, 20, |_| false).step(0, gdk::Key::Down, 2, |_| false),
            None
        );
    }

    #[test]
    fn the_keyboard_passes_titles() {
        let grid = Grid::new(6, 100, (100, 1), 10, 20, |_| false);
        let step = |at, key| grid.step(at, key, 3, |at| [0, 3].contains(&at));
        assert_eq!((step(2, gdk::Key::Down), step(4, gdk::Key::Up)), (Some(4), Some(2)));
        assert_eq!((step(1, gdk::Key::Up), step(5, gdk::Key::Home)), (Some(1), Some(1)));
        assert_eq!((step(5, gdk::Key::Down), step(1, gdk::Key::End)), (Some(5), Some(5)));
        assert_eq!(grid.step(1, gdk::Key::Down, 3, |_| true), None);
    }
}
