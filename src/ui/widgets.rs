//! Building blocks that the pages share.

use gtk::{Align, Orientation, gdk, glib, gsk, pango, prelude::*};

use super::look;
use crate::config::Style;

/// Line drawings on a 24 by 24 grid. They take the color of the text around them.
fn icon_path(name: &str) -> &'static str {
    match name {
        "alert" => "M12 4l9 16h-18z M12 10v4 M12 17h0.1",
        "box" => "M4 8l8 -4l8 4v8l-8 4l-8 -4z M4 8l8 4l8 -4 M12 12v8",
        "branch" => {
            "M7 7v10 M7 14c0 -3 10 -1 10 -5 M5 5a2 2 0 1 0 4 0a2 2 0 1 0 -4 0 \
             M5 19a2 2 0 1 0 4 0a2 2 0 1 0 -4 0 M15 7a2 2 0 1 0 4 0a2 2 0 1 0 -4 0"
        }
        "check" => "M5 13l4 4l10 -10",
        "chevron" => "M6 9l6 6l6 -6",
        "clock" => "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0 -18 M12 7v5l3 2",
        "close" => "M6 6l12 12 M18 6l-12 12",
        "compare" => "M4 8h13 M14 5l3 3l-3 3 M20 16h-13 M10 13l-3 3l3 3",
        "copy" => "M8 8h12v12h-12z M16 8v-4h-12v12h4",
        "cpu" => "M7 7h10v10h-10z M10 3v4 M14 3v4 M10 17v4 M14 17v4 M3 10h4 M3 14h4 M17 10h4 M17 14h4",
        "delete" => "M4 7h16 M9 7v-3h6v3 M6 7l1 13h10l1 -13 M10 11v5 M14 11v5",
        "download" => "M12 4v11 M7 10l5 5l5 -5 M5 20h14",
        "drive" => "M3 14h18v4a1 1 0 0 1 -1 1h-16a1 1 0 0 1 -1 -1z M3 14l3 -9h12l3 9 M17 16.5h0.5",
        "folder" => "M3 6a1 1 0 0 1 1 -1h5l2 2h9a1 1 0 0 1 1 1v10a1 1 0 0 1 -1 1h-16a1 1 0 0 1 -1 -1z",
        "graphics" => "M3 7h18v10h-18z M8 12a2 2 0 1 0 4 0a2 2 0 1 0 -4 0 M16 10v4 M6 17v3 M3 4v3",
        "home" => "M4 11l8 -7l8 7 M6 10v10h12v-10",
        "info" => "M12 11v5 M12 8h0.1 M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0 -18",
        "kernel" => "M12 3l8 4.5v9l-8 4.5l-8 -4.5v-9z M9 12a3 3 0 1 0 6 0a3 3 0 1 0 -6 0",
        "laptop" => "M5 5h14v11h-14z M2 19h20",
        "layers" => "M12 4l9 5l-9 5l-9 -5z M3 14l9 5l9 -5",
        "link" => "M9 15l6 -6 M11 7l2 -2a4 4 0 0 1 6 6l-2 2 M13 17l-2 2a4 4 0 0 1 -6 -6l2 -2",
        "lock" => "M6 11h12v9h-12z M8 11v-3a4 4 0 0 1 8 0v3",
        "memory" => "M3 7h18v8h-18z M7 7v5 M12 7v5 M17 7v5 M5 15v3 M10 15v3 M14 15v3 M19 15v3",
        "minus" => "M5 12h14",
        "monitor" => "M3 5h18v11h-18z M12 16v4 M8 20h8",
        "next" => "M9 5l7 7l-7 7",
        "play" => "M7 5l12 7l-12 7z",
        "plus" => "M12 5v14 M5 12h14",
        "power" => "M12 4v8 M7 7a7 7 0 1 0 10 0",
        "refresh" => "M20 11a8 8 0 0 0 -14 -4l-2 2 M4 5v4h4 M4 13a8 8 0 0 0 14 4l2 -2 M20 19v-4h-4",
        "restore" => "M4 12a8 8 0 1 0 3 -6l-3 3 M4 4v5h5",
        "search" => "M4 10a6 6 0 1 0 12 0a6 6 0 1 0 -12 0 M14.5 14.5l5.5 5.5",
        "settings" => {
            "M4 7h9 M17 7h3 M13 7a2 2 0 1 0 4 0a2 2 0 1 0 -4 0 M4 17h3 M11 17h9 M7 17a2 2 0 1 0 4 0a2 2 0 1 0 -4 0"
        }
        "sparkles" => {
            "M10 5l1.8 5.2l5.2 1.8l-5.2 1.8l-1.8 5.2l-1.8 -5.2l-5.2 -1.8l5.2 -1.8z M18 3v4 M16 5h4 M18 17v4 M16 19h4"
        }
        "stop" => "M7 7h10v10h-10z",
        "switches" => {
            "M8 5h8a3.5 3.5 0 0 1 0 7h-8a3.5 3.5 0 0 1 0 -7z M8 8.5h0.1 M8 15h8a3 3 0 0 1 0 6h-8a3 3 0 0 1 0 -6z M16 18h0.1"
        }
        "terminal" => "M5 7l5 5l-5 5 M12 18h7",
        "up" => "M12 20v-14 M6 11l6 -6l6 6",
        _ => "M12 11v5 M12 8h0.1",
    }
}

pub fn icon(name: &str) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().valign(Align::Center).halign(Align::Center).build();
    // The logo is the only one that is filled.
    let path = (name != "flake").then(|| gsk::Path::parse(icon_path(name)).expect("icon paths are valid"));
    resize_icon(&area, crate::ui::scale());
    area.set_draw_func(move |area, context, width, height| {
        let side = f64::from(width.min(height));
        context.translate((f64::from(width) - side) / 2.0, (f64::from(height) - side) / 2.0);
        context.scale(side / 24.0, side / 24.0);
        let color = area.color();
        context.set_source_rgba(
            color.red().into(),
            color.green().into(),
            color.blue().into(),
            color.alpha().into(),
        );
        context.set_line_width(1.8);
        context.set_line_cap(gtk::cairo::LineCap::Round);
        context.set_line_join(gtk::cairo::LineJoin::Round);
        let _ = if let Some(path) = &path {
            path.to_cairo(context);
            context.stroke()
        } else {
            super::logo::icon(context, 24.0);
            context.fill()
        };
    });
    area
}

fn resize_icon(area: &gtk::DrawingArea, scale: f32) {
    let size = (18.0 * scale).round() as i32;
    area.set_content_width(size);
    area.set_content_height(size);
}

/// A length in the current interface size, for things that are drawn.
pub fn pxf(value: f32) -> f32 {
    value * crate::ui::scale()
}

/// Spacing in the current interface size.
pub fn px(value: f32) -> i32 {
    (value * crate::ui::scale()).round() as i32
}

pub fn column(spacing: f32) -> gtk::Box {
    gtk::Box::new(Orientation::Vertical, px(spacing))
}

pub fn line(spacing: f32) -> gtk::Box {
    gtk::Box::new(Orientation::Horizontal, px(spacing))
}

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .css_classes(classes)
        .ellipsize(pango::EllipsizeMode::End)
        .build()
}

pub fn paragraph(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .css_classes(classes)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .natural_wrap_mode(gtk::NaturalWrapMode::None)
        .build()
}

pub fn button(symbol: &str, text: &str, classes: &[&str], action: impl Fn() + 'static) -> gtk::Button {
    let content = line(8.0);
    content.set_halign(Align::Center);
    content.append(&icon(symbol));
    content.append(&gtk::Label::new(Some(text)));
    let button = gtk::Button::builder().child(&content).css_classes(classes).valign(Align::Center).build();
    button.connect_clicked(move |_| action());
    button
}

pub fn text_button(text: &str, classes: &[&str], action: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::builder().label(text).css_classes(classes).valign(Align::Center).build();
    button.connect_clicked(move |_| action());
    button
}

pub fn icon_button(symbol: &str, tooltip: &str, action: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::builder()
        .child(&icon(symbol))
        .tooltip_text(tooltip)
        .css_classes(["ghost", "icon"])
        .valign(Align::Center)
        .build();
    button.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    button.connect_clicked(move |_| action());
    button
}

pub fn card(spacing: f32) -> gtk::Box {
    let card = column(spacing);
    card.add_css_class("card");
    card
}

/// A setting: what it is on the left, the control on the right. Without enough room the control goes below.
pub fn setting(title: &str, description: &str, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = line(16.0);
    row.add_css_class("setting");
    let words = column(2.0);
    words.set_hexpand(true);
    words.set_valign(Align::Center);
    words.append(&paragraph(title, &[]));
    if !description.is_empty() {
        words.append(&paragraph(description, &["caption"]));
    }
    row.append(&words);
    control.set_valign(Align::Center);
    row.append(control);
    set_narrow(row.upcast_ref(), crate::ui::narrow());
    row
}

/// Adapts everything inside a page to the room there is.
pub fn set_narrow(widget: &gtk::Widget, narrow: bool) {
    if widget.has_css_class("sides")
        && let Some(sides) = widget.downcast_ref::<gtk::Box>()
    {
        sides.set_orientation(if narrow { Orientation::Vertical } else { Orientation::Horizontal });
    }
    // A switch is small enough to stay where it is.
    if widget.has_css_class("setting")
        && let Some(row) = widget.downcast_ref::<gtk::Box>()
        && let Some(control) = row.last_child()
        && !control.is::<gtk::Switch>()
    {
        row.set_orientation(if narrow { Orientation::Vertical } else { Orientation::Horizontal });
        row.set_spacing(px(if narrow { 8.0 } else { 16.0 }));
        control.set_halign(if narrow { Align::Start } else { Align::Fill });
        return;
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        set_narrow(&current, narrow);
        child = current.next_sibling();
    }
}

/// A card with its title: above it, or in the line of its frame, as the style wants it.
pub fn titled(title: &str, aside: Option<&gtk::Widget>, card: &gtk::Box) -> gtk::Widget {
    let head = line(12.0);
    head.add_css_class("head");
    let name = label(title, &["section"]);
    name.set_valign(Align::Center);
    head.append(&name);
    if let Some(aside) = aside {
        let space = gtk::Box::builder().hexpand(true).build();
        head.append(&space);
        aside.set_valign(Align::Center);
        aside.add_css_class("aside");
        head.append(aside);
    }
    if look().style == Style::Console {
        card.add_css_class("framed");
        return Frame::around(&head, card).upcast();
    }
    let section = column(8.0);
    section.append(&head);
    section.append(card);
    section.upcast()
}

mod frame {
    use gtk::{glib, graphene, prelude::*, subclass::prelude::*};

    /// The upper line of a card is somewhere in here, also on monitors with a scale like 1.12.
    const LINE: f32 = 2.0;

    /// Puts the middle of a title onto the upper line of a card, however tall the title is.
    #[derive(Default)]
    pub struct Frame;

    #[glib::object_subclass]
    impl ObjectSubclass for Frame {
        const NAME: &'static str = "NixManagerFrame";
        type Type = super::Frame;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("framed");
        }
    }

    impl ObjectImpl for Frame {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Frame {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, size: i32) -> (i32, i32, i32, i32) {
            let (Some(head), Some(card)) = (self.obj().first_child(), self.obj().last_child()) else {
                return (0, 0, -1, -1);
            };
            let (head_least, head_best, ..) = head.measure(orientation, size);
            let (least, best, ..) = card.measure(orientation, size);
            if orientation == gtk::Orientation::Horizontal {
                (least.max(head_least), best.max(head_best), -1, -1)
            } else {
                (least + head_least / 2, best + head_best / 2, -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let (Some(head), Some(card)) = (self.obj().first_child(), self.obj().last_child()) else {
                return;
            };
            let (_, tall, ..) = head.measure(gtk::Orientation::Vertical, width);
            let below = gtk::Allocation::new(0, tall / 2, width, height - tall / 2);
            if let Some(fill) = head.next_sibling() {
                // GTK wants to be asked before it gives room to something.
                fill.measure(gtk::Orientation::Horizontal, -1);
                fill.size_allocate(&below, -1);
            }
            card.size_allocate(&below, -1);
            head.size_allocate(&gtk::Allocation::new(0, 0, width, tall), -1);
        }

        /// The color of the card is drawn as a whole, and its line without the part behind the titles.
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let frame = self.obj();
            let (Some(head), Some(card)) = (frame.first_child(), frame.last_child()) else { return };
            if let Some(fill) = head.next_sibling() {
                frame.snapshot_child(&fill, snapshot);
            }
            let drawing = gtk::Snapshot::new();
            frame.snapshot_child(&card, &drawing);
            if let (Some(node), Some(bounds)) = (drawing.to_node(), card.compute_bounds(&*frame)) {
                let draw = |x: f32, y: f32, width: f32, height: f32| {
                    if width > 0.0 {
                        snapshot.push_clip(&graphene::Rect::new(x, y, width, height));
                        snapshot.append_node(&node);
                        snapshot.pop();
                    }
                };
                let line = bounds.y() + LINE;
                let mut x = bounds.x();
                let mut title = head.first_child();
                while let Some(current) = title {
                    let is_title = current.has_css_class("section") || current.has_css_class("aside");
                    if is_title
                        && current.is_visible()
                        && let Some(gap) = current.compute_bounds(&*frame)
                    {
                        draw(x, bounds.y(), gap.x() - x, LINE);
                        x = gap.x() + gap.width();
                    }
                    title = current.next_sibling();
                }
                draw(x, bounds.y(), bounds.x() + bounds.width() - x, LINE);
                draw(bounds.x(), line, bounds.width(), bounds.height() - LINE);
            }
            frame.snapshot_child(&head, snapshot);
        }
    }
}

gtk::glib::wrapper! {
    pub struct Frame(ObjectSubclass<frame::Frame>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Frame {
    fn around(head: &gtk::Box, card: &gtk::Box) -> Self {
        let frame: Self = gtk::glib::Object::new();
        head.set_parent(&frame);
        gtk::Box::builder().css_classes(["fill"]).can_target(false).build().set_parent(&frame);
        card.set_parent(&frame);
        frame
    }
}

/// A titled card whose rows are divided by lines.
pub struct Section(gtk::Box);

impl Section {
    pub fn new(page: &gtk::Box, title: &str) -> Self {
        let card = card(0.0);
        page.append(&titled(title, None, &card));
        Self(card)
    }

    pub fn add(&self, row: &impl IsA<gtk::Widget>) {
        if self.0.first_child().is_some() {
            self.0.append(&separator());
        }
        self.0.append(row);
    }
}

pub fn toggle(active: bool, changed: impl Fn(bool) + 'static) -> gtk::Switch {
    let switch = gtk::Switch::builder().active(active).valign(Align::Center).build();
    switch.connect_active_notify(move |switch| changed(switch.is_active()));
    switch
}

/// A row of buttons of which exactly one is chosen.
pub fn segments(options: &[&str], chosen: usize, changed: impl Fn(usize) + Clone + 'static) -> gtk::Box {
    let group = gtk::Box::builder().css_classes(["segments"]).valign(Align::Center).build();
    let mut first: Option<gtk::ToggleButton> = None;
    for (index, text) in options.iter().enumerate() {
        let button = gtk::ToggleButton::builder().label(*text).active(index == chosen).build();
        button.set_group(first.as_ref());
        let changed = changed.clone();
        button.connect_toggled(move |button| {
            if button.is_active() {
                changed(index);
            }
        });
        first.get_or_insert_with(|| button.clone());
        group.append(&button);
    }
    group
}

pub fn choice(options: &[&str], chosen: usize, changed: impl Fn(usize) + 'static) -> gtk::DropDown {
    let list = gtk::DropDown::from_strings(options);
    list.set_selected(chosen as u32);
    list.set_valign(Align::Center);
    list.connect_selected_notify(move |list| changed(list.selected() as usize));
    list
}

pub fn separator() -> gtk::Separator {
    gtk::Separator::new(Orientation::Horizontal)
}

pub fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(child)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .build()
}

pub fn clear(container: &gtk::Box) {
    // GTK would otherwise look for the next focus among widgets that are on their way out.
    if let Some(root) = container.root()
        && root.focus().is_some_and(|focus| focus.is_ancestor(container))
    {
        root.set_focus(gtk::Widget::NONE);
    }
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

pub fn copy_text(text: &str) {
    if let Some(display) = gdk::Display::default() {
        display.clipboard().set_text(text);
    }
}

pub fn badge(text: &str, kind: &str) -> gtk::Label {
    let badge = label(text, &["badge", kind]);
    badge.set_valign(Align::Center);
    badge.set_ellipsize(pango::EllipsizeMode::None);
    badge
}

/// The usual row of a list: a symbol, a name with something quieter below it, and whatever belongs to the right.
pub fn row(symbol: &str, name: &str, detail: &str) -> gtk::Box {
    let row = line(12.0);
    row.add_css_class("line");
    if !symbol.is_empty() {
        row.append(&icon(symbol));
    }
    let words = column(2.0);
    words.set_hexpand(true);
    words.set_valign(Align::Center);
    words.append(&label(name, &[]));
    if !detail.is_empty() {
        words.append(&label(detail, &["caption"]));
    }
    row.append(&words);
    row
}

/// Something that turns while the program waits.
pub fn spinner() -> gtk::Spinner {
    gtk::Spinner::builder().spinning(true).valign(Align::Center).build()
}

/// A page without anything to show says why, and what to do about it.
pub fn empty(symbol: &str, title: &str, text: &str) -> gtk::Box {
    let words = column(6.0);
    words.add_css_class("empty");
    let sign = icon(symbol);
    let size = px(34.0);
    sign.set_content_width(size);
    sign.set_content_height(size);
    words.append(&sign);
    for (text, classes) in [(title, "heading"), (text, "dim")] {
        let label = paragraph(text, &[classes]);
        label.set_xalign(0.5);
        label.set_justify(gtk::Justification::Center);
        words.append(&label);
    }
    words
}

/// Children side by side, or below each other where there is no room for that.
pub fn sides(spacing: f32) -> gtk::Box {
    let sides = line(spacing);
    sides.add_css_class("sides");
    sides.set_homogeneous(true);
    set_narrow(sides.upcast_ref(), crate::ui::narrow());
    sides
}

/// Something narrow beside something wide, or above it where there is no room for both.
pub fn split(narrow: &impl IsA<gtk::Widget>, wide: &impl IsA<gtk::Widget>, width: f32) -> gtk::Box {
    let both = column(16.0);
    wide.set_hexpand(true);
    if !crate::ui::wide() {
        both.append(narrow);
        both.append(wide);
        return both;
    }
    // In shares of the page. In a box, a long text would ask for more room than its part should have, and get it.
    let grid = gtk::Grid::builder().column_homogeneous(true).column_spacing(px(20.0)).build();
    let share = (width / 110.0).round().clamp(1.0, 10.0) as i32;
    narrow.set_valign(Align::Start);
    wide.set_valign(Align::Start);
    grid.attach(narrow, 0, 0, share, 1);
    grid.attach(wide, share, 0, 11 - share, 1);
    both.append(&grid);
    both
}

mod bar {
    use gtk::{glib, prelude::*, subclass::prelude::*};

    /// Words with buttons beside them, or below them where there is no room for both.
    #[derive(Default)]
    pub struct Bar;

    #[glib::object_subclass]
    impl ObjectSubclass for Bar {
        const NAME: &'static str = "NixManagerBar";
        type Type = super::Bar;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Bar {}

    /// A button, and the width that it wants.
    type Sized = (gtk::Widget, i32);

    /// The words, and the buttons with the width that each of them wants.
    fn parts(bar: &gtk::Widget) -> (Option<gtk::Widget>, Vec<Sized>) {
        let mut children = std::iter::successors(bar.first_child(), WidgetExt::next_sibling);
        let words = children.next();
        let wide = |child: gtk::Widget| {
            let wide = child.measure(gtk::Orientation::Horizontal, -1).1;
            (child, wide)
        };
        (words, children.filter(|child| child.should_layout()).map(wide).collect())
    }

    fn sum(buttons: &[Sized]) -> i32 {
        buttons.iter().map(|(_, wide)| wide + super::px(10.0)).sum()
    }

    /// Whether the words still have enough room beside the buttons.
    fn is_beside(words: &gtk::Widget, buttons: &[Sized], width: i32) -> bool {
        let wanted = words.measure(gtk::Orientation::Horizontal, -1).1.min(super::px(190.0));
        width < 0 || sum(buttons) + wanted <= width
    }

    /// Splits off the first buttons that have no room in a row of their own. They go beside the words.
    fn split(buttons: &[Sized], width: i32) -> (&[Sized], &[Sized]) {
        let fits = |at: &usize| sum(&buttons[*at..]) - super::px(10.0) <= width;
        let at = (0..buttons.len()).find(fits).unwrap_or(buttons.len().saturating_sub(1));
        buttons.split_at(at)
    }

    /// How tall the tallest of these is.
    fn tall(buttons: &[Sized]) -> i32 {
        let one = |(button, _): &Sized| button.measure(gtk::Orientation::Vertical, -1).1;
        buttons.iter().map(one).max().unwrap_or(0)
    }

    impl LayoutManagerImpl for Bar {
        fn request_mode(&self, _: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, bar: &gtk::Widget, way: gtk::Orientation, size: i32) -> (i32, i32, i32, i32) {
            let (Some(words), buttons) = parts(bar) else { return (0, 0, -1, -1) };
            let (least, wanted, ..) = words.measure(way, -1);
            if way == gtk::Orientation::Horizontal {
                return (least.max(super::px(120.0)), wanted + sum(&buttons), -1, -1);
            }
            let tall = if is_beside(&words, &buttons, size) || buttons.is_empty() {
                wanted.max(tall(&buttons))
            } else {
                let (above, below) = split(&buttons, size);
                wanted.max(tall(above)) + super::px(10.0) + tall(below)
            };
            (tall, tall, -1, -1)
        }

        fn allocate(&self, bar: &gtk::Widget, width: i32, height: i32, _: i32) {
            let (Some(words), buttons) = parts(bar) else { return };
            let place = |widget: &gtk::Widget, x: i32, y: i32, width: i32, height: i32| {
                widget.size_allocate(&gtk::Allocation::new(x, y, width, height), -1);
            };
            let gap = super::px(10.0);
            let beside = |buttons: &[Sized], height: i32| {
                let all = sum(buttons);
                place(&words, 0, 0, width - all, height);
                let mut x = width - all + gap;
                for (button, wide) in buttons {
                    place(button, x, 0, *wide, height);
                    x += wide + gap;
                }
            };
            if is_beside(&words, &buttons, width) {
                return beside(&buttons, height);
            }
            let (above, buttons) = split(&buttons, width);
            let tall = words.measure(gtk::Orientation::Vertical, -1).1.max(tall(above));
            beside(above, tall);
            // All of them together fill the row, each with a share that fits to its words.
            let (count, all) = (buttons.len() as i32, sum(buttons) - gap);
            let (mut x, left) = (0, width - all);
            for (at, (button, wide)) in buttons.iter().enumerate() {
                let least = button.measure(gtk::Orientation::Horizontal, -1).0;
                let is_last = at as i32 == count - 1;
                let own = if is_last { width - x } else { wide + left / count };
                place(button, x, tall + gap, own.max(least), height - tall - gap);
                x += own.max(least) + gap;
            }
        }
    }
}

gtk::glib::wrapper! {
    pub struct Bar(ObjectSubclass<bar::Bar>)
        @extends gtk::LayoutManager;
}

/// The bar below a page: on the left what it is about, on the right what can be done. The best comes last. Without
/// enough room, the buttons go below the words, and those that do not fit there stay beside them.
pub fn dock(title: &str, detail: &str) -> gtk::Box {
    let row = line(0.0);
    row.set_layout_manager(Some(gtk::glib::Object::new::<Bar>()));
    let words = column(0.0);
    words.set_hexpand(true);
    words.set_valign(Align::Center);
    words.append(&label(title, &["heading"]));
    if !detail.is_empty() {
        words.append(&label(detail, &["caption"]));
    }
    row.append(&words);
    row
}

/// Small things in a row that goes on in the next line where there is no room.
pub fn chips(count: usize) -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(px(8.0) as u32)
        .row_spacing(px(8.0) as u32)
        .max_children_per_line(count.max(1) as u32)
        .halign(Align::Start)
        .build()
}

/// GTK wraps everything in a row like this in something that takes the keyboard first and does nothing with it.
pub fn insert(row: &gtk::FlowBox, widget: &impl IsA<gtk::Widget>) {
    let place = gtk::FlowBoxChild::builder().child(widget).focusable(false).build();
    row.insert(&place, -1);
}

/// Large parts below each other, or in two columns where there is room. Each goes where there is less so far.
pub fn columns(parts: Vec<(usize, gtk::Widget)>) -> gtk::Box {
    let whole = line(20.0);
    whole.set_homogeneous(true);
    let count = if crate::ui::wide() { 2 } else { 1 };
    let mut sides: Vec<(usize, gtk::Box)> = (0..count).map(|_| (0, column(18.0))).collect();
    for (size, part) in parts {
        if let Some(side) = sides.iter_mut().min_by_key(|(size, _)| *size) {
            side.0 += size;
            side.1.append(&part);
        }
    }
    for (_, side) in sides {
        side.set_valign(Align::Start);
        whole.append(&side);
    }
    whole
}

/// Text that a screen reader says and a pointer shows, for something that has no words of its own.
pub fn describe(widget: &impl IsA<gtk::Widget>, text: &str) {
    widget.set_tooltip_text(Some(text));
    widget.upcast_ref::<gtk::Widget>().update_property(&[gtk::accessible::Property::Label(text)]);
}

/// Runs blocking work on another thread and continues here with its result. That always comes, also if the work has a bug.
pub fn background<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
    then: impl FnOnce(anyhow::Result<T>) + 'static,
) {
    glib::spawn_future_local(async move {
        let result = gtk::gio::spawn_blocking(|| crate::engine::explain::guarded(work)).await;
        then(result.unwrap_or_else(|_| Err(anyhow::anyhow!("The work was never done"))));
    });
}
