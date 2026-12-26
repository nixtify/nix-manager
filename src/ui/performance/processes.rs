//! The list of programs. Every row has its numbers as text, and small blocks beside them where there is room.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::{Align, gdk, pango, prelude::*};

use super::{
    blocks::Meter,
    device::Grow,
    order::{Line, Sort, need},
    picture::{Canvas, Picture},
    words::NONE,
};
use crate::ui::{
    list::{List, Row},
    pane::Pane,
    seek::Seek,
    widgets::{badge, describe, icon, label, line, paragraph, px, set_class, set_text},
    words,
};

/// Something that somebody does in the list.
pub enum Act {
    /// Another row is chosen, by its key, or none any more.
    Choose(Option<String>),
    /// Shows the processes of a program, or hides them.
    Turn(String),
    Sort(Sort),
    Seek(String),
    /// Makes the list larger, or small again.
    Grow,
}

/// Between two columns, and between a number and its blocks.
const APART: (f32, f32) = (14.0, 8.0);
/// So many blocks show how large a number is.
const BLOCKS: usize = 10;
/// The least and the most that a block takes with its gap.
const BLOCK: (f32, f32) = (4.0, 6.0);
/// Names are what people look for, so they get so much room before there is any for blocks. Most fit into it, with how
/// many processes they have.
const NAME: f32 = 215.0;
/// With less than this for a name, it does not say how many processes it has.
const COUNTED: f32 = 180.0;

/// One number of every program.
struct Column {
    sort: Sort,
    title: &'static str,
    /// How much room its longest number takes.
    wide: f32,
    hint: &'static str,
}

const COLUMNS: [Column; 5] = [
    Column { sort: Sort::Processor, title: "CPU", wide: 50.0, hint: "Part of the whole processor" },
    Column { sort: Sort::Memory, title: "Memory", wide: 70.0, hint: "Every block is 1 GiB" },
    Column {
        sort: Sort::Graphics,
        title: "GPU",
        wide: 50.0,
        hint: "Part of the graphics card. Only your own programs tell it",
    },
    Column {
        sort: Sort::Video,
        title: "VRAM",
        wide: 66.0,
        hint: "Memory of the graphics card. Only your own programs tell it",
    },
    Column {
        sort: Sort::Disk,
        title: "Disk",
        wide: 72.0,
        hint: "Read and written in a second. Only your own programs tell it",
    },
];

/// What there is room for. All rows and the head share it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shape {
    /// How wide a block is with its gap. Nothing if there are no blocks.
    block: i32,
    /// Whether all numbers have a place. Otherwise there are only three of them.
    has_all: bool,
    /// The third number, if there are only three: the one that somebody sorts by.
    third: Sort,
    /// Whether a name says how many processes it has.
    has_count: bool,
    has_graphics: bool,
}

impl Shape {
    /// Names come first and then the numbers. More than three are only there if all of them have blocks.
    fn fitting(width: i32, has_graphics: bool, sort: Sort) -> Self {
        let third = match sort {
            Sort::Video | Sort::Disk => sort,
            _ if has_graphics => Sort::Graphics,
            _ => Sort::Disk,
        };
        let with = |has_all| {
            let shape = Self { has_all, third, has_graphics, ..Self::default() };
            let columns = COLUMNS.iter().filter(|column| shape.has(column));
            let numbers: i32 = columns.clone().map(|column| px(column.wide) + px(APART.0)).sum();
            let left = (width - numbers - px(NAME)) / columns.count() as i32;
            let block = (left - px(APART.1)) / BLOCKS as i32;
            let block = if block < px(BLOCK.0) { 0 } else { block.min(px(BLOCK.1)) };
            Self { block, has_count: width - numbers >= px(COUNTED), ..shape }
        };
        Some(with(true)).filter(|shape| shape.block > 0).unwrap_or_else(|| with(false))
    }

    fn has(self, column: &Column) -> bool {
        match column.sort {
            Sort::Graphics | Sort::Video if !self.has_graphics => false,
            Sort::Graphics | Sort::Video | Sort::Disk => self.has_all || column.sort == self.third,
            _ => true,
        }
    }

    /// How wide all blocks of a number are.
    fn blocks(self) -> i32 {
        self.block * BLOCKS as i32
    }
}

/// What the rows need to know beside their own line.
#[derive(Default)]
struct Common {
    width: Cell<i32>,
    has_graphics: Cell<bool>,
    sort: Cell<Sort>,
    shape: Cell<Shape>,
    /// The program that the page is about.
    main: RefCell<Option<String>>,
    /// The program that is on its way out.
    closing: RefCell<Option<String>>,
}

struct Program {
    widget: gtk::Box,
    turn: gtk::Box,
    name: gtk::Label,
    sign: gtk::Label,
    count: gtk::Label,
    fields: Vec<Field>,
    key: Rc<RefCell<String>>,
    common: Rc<Common>,
}

struct Field {
    widget: gtk::Box,
    text: gtk::Label,
    meter: Rc<Picture<Meter>>,
}

impl Field {
    fn new(column: &Column) -> Self {
        let (widget, text) = (line(APART.1), label("", &["number"]));
        text.set_xalign(1.0);
        text.set_width_request(px(column.wide));
        text.set_ellipsize(pango::EllipsizeMode::None);
        let meter = Picture::new(Meter::new(Some(BLOCKS)), 12.0, |_| {});
        meter.area.set_hexpand(false);
        meter.area.set_valign(Align::Center);
        meter.area.set_can_target(false);
        widget.append(&text);
        widget.append(&meter.area);
        Self { widget, text, meter }
    }
}

impl Program {
    fn new(common: &Rc<Common>, act: &Rc<dyn Fn(Act)>) -> Self {
        let widget = line(APART.0);
        widget.add_css_class("program");
        let (names, turn, name) = (line(8.0), line(0.0), label("", &["name"]));
        turn.add_css_class("chevron");
        turn.append(&icon("next"));
        turn.set_valign(Align::Center);
        let key = Rc::new(RefCell::new(String::new()));
        let click = gtk::GestureClick::new();
        let (own, act) = (Rc::clone(&key), Rc::clone(act));
        click.connect_pressed(|click, _, _, _| {
            click.set_state(gtk::EventSequenceState::Claimed);
        });
        click.connect_released(move |_, _, _, _| {
            let key = own.borrow().clone();
            act(Act::Turn(key));
        });
        turn.add_controller(click);
        let (sign, count) = (badge("old", ""), label("", &["quiet"]));
        count.set_ellipsize(pango::EllipsizeMode::None);
        for part in
            [turn.upcast_ref::<gtk::Widget>(), name.upcast_ref(), sign.upcast_ref(), count.upcast_ref()]
        {
            names.append(part);
        }
        names.set_hexpand(true);
        widget.append(&names);
        let fields: Vec<Field> = COLUMNS.iter().map(Field::new).collect();
        fields.iter().for_each(|field| widget.append(&field.widget));
        Self { widget, turn, name, sign, count, fields, key, common: Rc::clone(common) }
    }
}

impl Row for Program {
    type Of = Line;

    fn key(line: &Line) -> &str {
        &line.key
    }

    fn widget(&self) -> gtk::Widget {
        self.widget.clone().upcast()
    }

    fn show(&self, line: &Line) {
        self.key.replace(line.key.clone());
        let is_process = line.number.is_some();
        let is_main = self.common.main.borrow().as_deref() == Some(&*line.key);
        let is_closing = self.common.closing.borrow().as_deref() == Some(&*line.key);
        set_text(&self.name, &line.name);
        set_class(&self.widget, "main", is_main);
        set_class(&self.widget, "foreign", !line.is_own);
        set_class(&self.widget, "process", is_process);
        self.turn.set_opacity(if line.count > 1 { 1.0 } else { 0.0 });
        self.turn.set_can_target(line.count > 1);
        set_class(&self.turn, "down", line.is_open);
        let sign = match () {
            () if is_closing => "closing",
            () if line.is_halted => "suspended",
            () if line.is_old && !is_process => "old",
            () => "",
        };
        self.sign.set_visible(!sign.is_empty());
        set_text(&self.sign, sign);
        let count = match line.number {
            Some(number) => number.to_string(),
            None if line.count > 1 => format!("×{}", line.count),
            None => String::new(),
        };
        let shape = self.common.shape.get();
        set_text(&self.count, &count);
        self.count.set_visible(shape.has_count && !count.is_empty());
        for (field, column) in self.fields.iter().zip(&COLUMNS) {
            field.widget.set_visible(shape.has(column));
            if !shape.has(column) {
                continue;
            }
            let need = need(&line.usage, column.sort);
            set_class(&field.text, "none", need.is_none());
            let (text, part) = need.unwrap_or_else(|| (NONE.into(), 0.0));
            set_text(&field.text, &text);
            field.meter.area.set_visible(shape.block > 0);
            field.meter.area.want(shape.blocks());
            if field.meter.set(part, if is_main { 0.95 } else { 0.55 }) {
                field.meter.refresh();
            }
        }
    }
}

/// The titles of the columns. A click on one sorts by it.
struct Head {
    widget: gtk::Box,
    name: gtk::Button,
    columns: Vec<Title>,
}

struct Title {
    place: gtk::Box,
    button: gtk::Button,
    text: gtk::Label,
    /// As wide as the blocks below it.
    space: Canvas,
}

impl Head {
    fn new(act: &Rc<dyn Fn(Act)>) -> Self {
        let widget = line(APART.0);
        widget.add_css_class("heads");
        let button = |text: &gtk::Label, hint: &str, sort: Sort| {
            let button = gtk::Button::builder().child(text).css_classes(["head"]).build();
            describe(&button, hint);
            let act = Rc::clone(act);
            button.connect_clicked(move |_| act(Act::Sort(sort)));
            button
        };
        let name = button(&label("Name", &[]), "Sort by name", Sort::Name);
        let rest = line(0.0);
        rest.set_hexpand(true);
        rest.append(&name);
        widget.append(&rest);
        let title = |column: &Column| {
            let (place, text) = (line(APART.1), label(column.title, &[]));
            text.set_xalign(1.0);
            text.set_ellipsize(pango::EllipsizeMode::None);
            let button = button(&text, &format!("Sort by {}. {}", column.title, column.hint), column.sort);
            button.set_width_request(px(column.wide));
            let space = Canvas::default();
            place.append(&button);
            place.append(&space);
            widget.append(&place);
            Title { place, button, text, space }
        };
        let columns = COLUMNS.iter().map(title).collect();
        Self { widget, name, columns }
    }

    fn show(&self, shape: Shape, sort: Sort) {
        set_class(&self.name, "sorted", sort == Sort::Name);
        for (title, column) in self.columns.iter().zip(&COLUMNS) {
            title.place.set_visible(shape.has(column));
            title.space.set_visible(shape.block > 0);
            title.space.want(shape.blocks());
            let is_sorted = column.sort == sort;
            set_class(&title.button, "sorted", is_sorted);
            let mark = if is_sorted { "▾ " } else { "" };
            set_text(&title.text, &format!("{mark}{}", column.title));
        }
    }
}

type Again = Rc<RefCell<Option<Box<dyn Fn()>>>>;

pub struct Processes {
    pub pane: Pane,
    list: List<Program>,
    head: Head,
    seek: Seek,
    count: gtk::Label,
    grow: Grow,
    /// Why there are no rows.
    nothing: gtk::Label,
    common: Rc<Common>,
    again: Again,
}

impl Processes {
    pub fn new(act: impl Fn(Act) + 'static) -> Self {
        let act: Rc<dyn Fn(Act)> = Rc::new(act);
        let pane = Pane::new("Processes");
        let common = Rc::<Common>::default();
        let (aside, count) = (line(10.0), label("", &["figure-now", "idle"]));
        aside.append(&count);
        let turned = Rc::clone(&act);
        let grow = Grow::new("Show more columns (7)".into(), move || turned(Act::Grow));
        aside.append(&grow.button);
        pane.set_aside(&aside);
        let typed = Rc::clone(&act);
        let seek = Seek::new("Find a program", move |text| typed(Act::Seek(text.into())));
        let head = Head::new(&act);
        let (rows, turned) = (Rc::clone(&common), Rc::clone(&act));
        let list = List::new(200.0, 1, move || Program::new(&rows, &turned));
        pane.add_row(&seek.widget);
        pane.add_row(&head.widget);
        pane.set_content(&list.widget);
        let opened = Rc::clone(&act);
        list.when_opened(move |line| {
            if line.count > 1 {
                opened(Act::Turn(line.key.clone()));
            }
        });
        let chosen = Rc::clone(&act);
        list.when_chosen(move |line| chosen(Act::Choose(line.map(|line| line.key.clone()))));
        let nothing = paragraph("", &["dim"]);
        nothing.set_halign(Align::Center);
        let this = Self { pane, list, head, seek, count, grow, nothing, common, again: Rc::default() };
        this.follow();
        this
    }

    /// Takes notice of how much room there is.
    fn follow(&self) {
        // A picture of nothing that is as wide as the list, because the list itself does not tell.
        let ruler = Picture::new(Meter::new(Some(1)), 0.0, |_| {});
        self.pane.add_row(&ruler.area);
        let (common, again) = (Rc::clone(&self.common), Rc::clone(&self.again));
        ruler.when_resized(move |width| {
            common.width.set(width);
            let shape = Shape::fitting(width, common.has_graphics.get(), common.sort.get());
            if common.shape.replace(shape) != shape
                && let Some(again) = &*again.borrow()
            {
                again();
            }
        });
    }

    /// Runs when the same rows have to be written again, because there is another amount of room.
    pub fn when_changed(&self, again: impl Fn() + 'static) {
        self.again.replace(Some(Box::new(again)));
    }

    pub fn set_large(&self, is_large: bool) {
        set_class(&self.pane, "large", is_large);
        self.grow.set(is_large);
    }

    /// Whether the keyboard is in the list, so that nothing may move.
    pub fn has_keyboard(&self) -> bool {
        self.list.widget.has_focus()
    }

    pub fn take_keyboard(&self) {
        self.list.widget.grab_focus();
    }

    /// Everything about the list that is not in its rows: how it is sorted, what is typed, and which program is the one
    /// that the page is about, or on its way out.
    pub fn frame(
        &self,
        (sort, sought): (Sort, &str),
        has_graphics: bool,
        main: Option<&str>,
        closing: Option<&str>,
    ) {
        self.common.has_graphics.set(has_graphics);
        self.common.sort.set(sort);
        self.common.shape.set(Shape::fitting(self.common.width.get(), has_graphics, sort));
        self.common.main.replace(main.map(String::from));
        self.common.closing.replace(closing.map(String::from));
        self.head.show(self.common.shape.get(), sort);
        self.seek.set(sought);
    }

    /// Shows these rows. `all` is how many programs there are, and `nothing` why none of them is here.
    pub fn show(&self, lines: Vec<Line>, all: usize, nothing: &str) {
        let shown = lines.iter().filter(|line| line.number.is_none()).count();
        set_text(
            &self.count,
            &if shown < all { format!("{shown} of {all}") } else { words::count(all, "program") },
        );
        set_text(&self.nothing, nothing);
        self.pane.say(lines.is_empty().then_some(self.nothing.upcast_ref()));
        self.list.set(lines);
    }

    pub fn choose(&self, key: Option<&str>) {
        self.list.choose(key);
    }

    /// Another order, or only some of the rows: that is another list, and it starts at its beginning.
    pub fn start(&self) {
        self.list.start();
    }
}

/// Whether a key in the list opens a program to its processes, or closes it.
pub fn turns(key: gdk::Key) -> Option<bool> {
    match key {
        gdk::Key::Right => Some(true),
        gdk::Key::Left => Some(false),
        _ => None,
    }
}
