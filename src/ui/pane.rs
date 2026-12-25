//! A part of a page with a frame of its own. Its title stands in the line, and only what is inside scrolls.

use std::cell::{Cell, RefCell};

use gtk::{Orientation, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use super::{
    look, style,
    widgets::{column, frame, label, px, pxf},
};
use crate::config::Style;

mod imp {
    use super::*;

    /// A frame, a title in its line, something at the right of that, and the inside.
    #[derive(Default)]
    pub struct Pane {
        pub(super) name: RefCell<Option<gtk::Label>>,
        pub(super) aside: RefCell<Option<gtk::Widget>>,
        pub(super) card: RefCell<Option<gtk::Box>>,
        /// The color behind everything, in the style that has a line around it.
        pub(super) fill: RefCell<Option<gtk::Box>>,
        pub(super) inside: RefCell<Option<gtk::Box>>,
        /// The content, or the words that stand there without any.
        pub(super) body: RefCell<Option<gtk::Stack>>,
        /// The content that is seen while there are no such words.
        pub(super) seen: RefCell<Option<gtk::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Pane {
        const NAME: &'static str = "NixManagerPane";
        type Type = super::Pane;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("pane");
        }
    }

    impl ObjectImpl for Pane {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Pane {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: Orientation, size: i32) -> (i32, i32, i32, i32) {
            let Some(inside) = &*self.inside.borrow() else { return (0, 0, -1, -1) };
            let edges = Edges::new();
            if orientation == Orientation::Horizontal {
                let (least, wanted, ..) = inside.measure(orientation, -1);
                return (least + 2 * edges.side, wanted + 2 * edges.side, -1, -1);
            }
            let width = if size < 0 { -1 } else { (size - 2 * edges.side).max(0) };
            let below = self.aside_below(size.max(0)).map_or(0, |tall| tall + edges.gap);
            let (least, wanted, ..) = inside.measure(orientation, width);
            let around = edges.top + edges.bottom + below;
            let enough = (least + px(style::LEAST)).min(wanted);
            (enough + around, wanted + around, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let edges = Edges::new();
            let give = |widget: &gtk::Widget, x: i32, y: i32, width: i32, height: i32| {
                // GTK wants to be asked before it gives room to something.
                let (least, ..) = widget.measure(Orientation::Horizontal, -1);
                widget.size_allocate(&gtk::Allocation::new(x, y, width.max(least), height), -1);
            };
            let frame = [self.fill.borrow(), self.card.borrow()];
            for part in frame.iter().filter_map(|part| part.as_ref()) {
                give(part.upcast_ref(), 0, edges.line, width, height - edges.line);
            }
            let row = px(style::ROW);
            let mut name_end = edges.title;
            if let Some(name) = &*self.name.borrow() {
                let wide = name.measure(Orientation::Horizontal, -1).1.min(width - 2 * edges.title);
                give(name.upcast_ref(), edges.title, 0, wide, row);
                name_end += wide;
            }
            let mut top = edges.top;
            let below = self.aside_below(width);
            if let Some(aside) = &*self.aside.borrow() {
                if let Some(tall) = below {
                    give(aside, edges.side, top, width - 2 * edges.side, tall);
                    top += tall + edges.gap;
                } else {
                    let room = width - edges.title - name_end;
                    let wide = aside.measure(Orientation::Horizontal, -1).1.min(room);
                    // Buttons are a little higher than the title, and stand on the same line.
                    let tall = height_at(aside, wide);
                    give(aside, width - edges.title - wide, (row - tall) / 2, wide, tall);
                }
            }
            if let Some(inside) = &*self.inside.borrow() {
                let tall = (height - top - edges.bottom).max(0);
                give(inside.upcast_ref(), edges.side, top, width - 2 * edges.side, tall);
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let pane = self.obj();
            if let Some(fill) = &*self.fill.borrow() {
                pane.snapshot_child(fill, snapshot);
            }
            if let Some(card) = &*self.card.borrow() {
                let name = self.name.borrow().clone().map(gtk::Widget::from);
                let aside = self.aside.borrow().clone();
                let beside = aside.filter(|_| self.aside_below(pane.width()).is_none());
                let titles = name.into_iter().chain(beside).filter(|_| self.fill.borrow().is_some());
                frame::draw(pane.upcast_ref(), card.upcast_ref(), titles, snapshot);
            }
            for part in [
                self.name.borrow().clone().map(gtk::Widget::from),
                self.aside.borrow().clone(),
                self.inside.borrow().clone().map(gtk::Widget::from),
            ] {
                part.iter().for_each(|part| pane.snapshot_child(part, snapshot));
            }
        }
    }

    impl Pane {
        /// How tall the part beside the title is below it, because there is no room for both in one line.
        fn aside_below(&self, width: i32) -> Option<i32> {
            let aside = self.aside.borrow().clone().filter(|aside| aside.is_visible())?;
            let name = self.name.borrow().clone()?;
            let edges = Edges::new();
            let wide = |widget: &gtk::Widget| widget.measure(Orientation::Horizontal, -1).1;
            let needed = wide(name.upcast_ref()) + edges.gap + wide(&aside) + 2 * edges.title;
            let own = width - 2 * edges.side;
            (needed > width && own > 0).then(|| height_at(&aside, own))
        }
    }

    /// How tall something is at this width. GTK complains if that is less than it needs.
    fn height_at(widget: &gtk::Widget, width: i32) -> i32 {
        let (least, ..) = widget.measure(Orientation::Horizontal, -1);
        widget.measure(Orientation::Vertical, width.max(least)).1
    }

    /// Lets what scrolls fade out where more of it is hidden.
    #[derive(Default)]
    pub struct Soft {
        pub(super) scroller: RefCell<Option<gtk::ScrolledWindow>>,
        /// How much of it fades at the top and at the bottom, from 0 to 1.
        pub(super) hidden: Cell<(f32, f32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Soft {
        const NAME: &'static str = "NixManagerSoft";
        type Type = super::Soft;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("soft");
        }
    }

    impl ObjectImpl for Soft {
        fn dispose(&self) {
            if let Some(scroller) = self.scroller.take() {
                scroller.unparent();
            }
        }
    }

    impl WidgetImpl for Soft {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: Orientation, size: i32) -> (i32, i32, i32, i32) {
            let Some(scroller) = &*self.scroller.borrow() else { return (0, 0, -1, -1) };
            let beside = beside();
            if orientation == Orientation::Horizontal {
                let (least, wanted, ..) = scroller.measure(orientation, size);
                return ((least - beside).max(0), (wanted - beside).max(0), -1, -1);
            }
            let (least, wanted, ..) =
                scroller.measure(orientation, if size < 0 { size } else { size + beside });
            (least, wanted, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            if let Some(scroller) = &*self.scroller.borrow() {
                scroller.size_allocate(&gtk::Allocation::new(0, 0, width + beside(), height), -1);
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let own = self.obj();
            let Some(scroller) = &*self.scroller.borrow() else { return };
            let (above, below) = self.hidden.get();
            let (width, height) = ((own.width() + beside()) as f32, own.height() as f32);
            let edge = pxf(style::SOFT).round().min((height / 2.0).floor());
            if (above, below) == (0.0, 0.0) || width <= 0.0 || edge <= 0.0 {
                own.snapshot_child(scroller, snapshot);
                return;
            }
            let drawing = gtk::Snapshot::new();
            own.snapshot_child(scroller, &drawing);
            let Some(node) = drawing.to_node() else { return };
            // Only the edges go through a mask, because letters would be drawn in another way there.
            let (top, bottom) = (if above > 0.0 { edge } else { 0.0 }, if below > 0.0 { edge } else { 0.0 });
            snapshot.push_clip(&graphene::Rect::new(0.0, top, width, height - top - bottom));
            snapshot.append_node(&node);
            snapshot.pop();
            for (hidden, outer, inner) in [(above, 0.0, edge), (below, height, height - edge)] {
                if hidden > 0.0 {
                    let part = graphene::Rect::new(0.0, f32::min(outer, inner), width, edge);
                    fade(snapshot, &node, &part, (outer, inner), 1.0 - hidden);
                }
            }
        }
    }

    /// The scrollbar has its place between the content and the frame, so that it covers nothing.
    pub(super) fn beside() -> i32 {
        px(style::INSIDE.0) - px(2.0)
    }

    /// Draws a part of something that gets fainter from the inner to the outer edge.
    fn fade(
        snapshot: &gtk::Snapshot,
        node: &gsk::RenderNode,
        part: &graphene::Rect,
        (outer, inner): (f32, f32),
        least: f32,
    ) {
        let stop =
            |offset: f32, alpha: f32| gsk::ColorStop::new(offset, gtk::gdk::RGBA::new(0.0, 0.0, 0.0, alpha));
        let at = |y: f32| graphene::Point::new(0.0, y);
        snapshot.push_mask(gsk::MaskMode::Alpha);
        snapshot.append_linear_gradient(part, &at(outer), &at(inner), &[stop(0.0, least), stop(1.0, 1.0)]);
        snapshot.pop();
        snapshot.push_clip(part);
        snapshot.append_node(node);
        snapshot.pop();
        snapshot.pop();
    }
}

glib::wrapper! {
    /// It has a title, and if wanted something at the right of it, rows that stand still above and below, and the
    /// content between them that scrolls. An `Arrangement` says where it stands and how tall it is.
    pub struct Pane(ObjectSubclass<imp::Pane>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

glib::wrapper! {
    pub struct Soft(ObjectSubclass<imp::Soft>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// The distances inside a pane.
struct Edges {
    /// Where the upper line is. A title stands on it, or above it.
    line: i32,
    /// Where the title begins, and how far everything else is from the side.
    title: i32,
    side: i32,
    top: i32,
    bottom: i32,
    gap: i32,
}

impl Edges {
    fn new() -> Self {
        let (row, side, gap) = (px(style::ROW), px(style::INSIDE.0), px(8.0));
        if look().style == Style::Console {
            Self { line: row / 2, title: px(style::INSIDE.1), side, top: row, bottom: 1, gap }
        } else {
            Self { line: row + gap, title: 0, side, top: row + 2 * gap, bottom: 1, gap }
        }
    }
}

impl Pane {
    pub fn new(title: &str) -> Self {
        let pane: Self = glib::Object::new();
        let own = pane.imp();
        let name = label(title, &["section"]);
        let (card, inside) = (super::widgets::card(0.0), column(0.0));
        card.set_can_target(false);
        if look().style == Style::Console {
            pane.add_css_class("console");
            card.add_css_class("framed");
            let fill = gtk::Box::builder().css_classes(["fill"]).can_target(false).build();
            fill.set_parent(&pane);
            own.fill.replace(Some(fill));
        }
        card.set_parent(&pane);
        name.set_parent(&pane);
        inside.set_parent(&pane);
        own.name.replace(Some(name));
        own.card.replace(Some(card));
        own.inside.replace(Some(inside));
        pane.set_widget_name(&format!("pane {title}").to_lowercase());
        pane.set_accessible_role(gtk::AccessibleRole::Region);
        pane.update_property(&[gtk::accessible::Property::Label(title)]);
        pane.set_hexpand(true);
        // How tall it is, only its arrangement knows.
        pane.set_vexpand(false);
        pane
    }

    pub fn set_title(&self, title: &str) {
        if let Some(name) = &*self.imp().name.borrow()
            && super::widgets::set_text(name, title)
        {
            self.update_property(&[gtk::accessible::Property::Label(title)]);
        }
    }

    /// Something small at the right of the title. Without room for both, it goes below it.
    pub fn set_aside(&self, aside: &impl IsA<gtk::Widget>) {
        aside.add_css_class("aside");
        // The keyboard comes here before it goes inside.
        aside.insert_before(self, self.imp().inside.borrow().as_ref());
        if let Some(before) = self.imp().aside.replace(Some(aside.clone().upcast())) {
            before.unparent();
        }
    }

    /// Adds a row that stands still, above the content or below it, in the order of these calls.
    pub fn add_row(&self, row: &impl IsA<gtk::Widget>) {
        if let Some(inside) = &*self.imp().inside.borrow() {
            inside.append(row);
        }
    }

    /// What scrolls. Something that scrolls on its own, like a `List`, is only given its room.
    pub fn set_content(&self, content: &impl IsA<gtk::Widget>) {
        self.turn_to(&self.add_content(content));
    }

    /// Adds something else that can stand there. What comes back is for `turn_to`, and keeps its position until then.
    pub fn add_content(&self, content: &impl IsA<gtk::Widget>) -> gtk::Widget {
        let own = self.imp();
        content.add_css_class("content");
        let soft: gtk::Widget = Soft::around(content).upcast();
        let body = own
            .body
            .borrow_mut()
            .get_or_insert_with(|| {
                let body = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
                self.add_row(&body);
                body
            })
            .clone();
        body.add_child(&soft);
        soft
    }

    /// Shows one of the contents, or gets it ready behind the words that stand there now.
    pub fn turn_to(&self, content: &gtk::Widget) {
        let own = self.imp();
        let before = own.seen.replace(Some(content.clone()));
        if let Some(body) = &*own.body.borrow()
            && (before.is_none() || body.visible_child() == before)
        {
            body.set_visible_child(content);
        }
    }

    /// Shows this in the middle, in place of the content. With `None` the content is there again.
    pub fn say(&self, words: Option<&gtk::Widget>) {
        let Some(body) = &*self.imp().body.borrow() else { return };
        let Some(content) = self.imp().seen.borrow().clone() else { return };
        if let Some(words) = words {
            words.set_valign(gtk::Align::Center);
            // The same words can come again and again.
            if words.parent().as_ref() != Some(body.upcast_ref()) {
                body.add_child(words);
            }
        }
        let before = body.visible_child().filter(|before| !before.is::<Soft>() && Some(before) != words);
        body.set_visible_child(words.unwrap_or(&content));
        // Only one of them is needed at a time.
        before.inspect(|before| body.remove(before));
    }
}

impl Soft {
    pub fn around(content: &impl IsA<gtk::Widget>) -> Self {
        let soft: Self = glib::Object::new();
        content.set_margin_end(imp::beside());
        let scroller = super::widgets::scrolled(content);
        scroller.set_propagate_natural_height(true);
        scroller.set_parent(&soft);
        let viewport = scroller.child().and_downcast::<gtk::Viewport>();
        let adjustment = scroller.vadjustment();
        let watch = |soft: &Self| {
            let soft = soft.downgrade();
            move |adjustment: &gtk::Adjustment| {
                if let Some(soft) = soft.upgrade() {
                    soft.look_at(adjustment);
                }
            }
        };
        adjustment.connect_value_changed(watch(&soft));
        adjustment.connect_changed(watch(&soft));
        soft.imp().scroller.replace(Some(scroller));
        soft.set_vexpand(true);
        // A list moves on its own.
        if let Some(viewport) = viewport {
            // GTK stops as soon as what has the focus is at the edge, where it would fade.
            viewport.set_scroll_to_focus(false);
            let own = soft.downgrade();
            let focus = soft.property_expression("root").chain_property::<gtk::Window>("focus-widget");
            focus.watch(Some(&soft), move || {
                if let Some(soft) = own.upgrade() {
                    soft.show_focus();
                }
            });
        }
        soft
    }

    /// Goes along with the keyboard. Nothing moves away from below a pointer.
    fn show_focus(&self) {
        let Some(window) = self.root().and_downcast::<gtk::Window>() else { return };
        let Some(scroller) = &*self.imp().scroller.borrow() else { return };
        let Some(content) = scroller.child().and_then(|viewport| viewport.first_child()) else { return };
        let focus = GtkWindowExt::focus(&window).filter(|focus| focus.is_ancestor(&content));
        let bounds = focus.and_then(|focus| focus.compute_bounds(&content));
        if let Some(bounds) = bounds.filter(|_| window.gets_focus_visible()) {
            let (top, far) = (f64::from(bounds.y()), f64::from(px(style::SOFT)));
            scroller.vadjustment().clamp_page(top - far, top + f64::from(bounds.height()) + far);
        }
    }

    /// The closer to the end, the less there is to fade.
    fn look_at(&self, adjustment: &gtk::Adjustment) {
        let far = f64::from(px(style::SOFT));
        let part = |hidden: f64| (hidden / far).clamp(0.0, 1.0) as f32;
        let below = adjustment.upper() - adjustment.page_size() - adjustment.value();
        let hidden = (part(adjustment.value() - adjustment.lower()), part(below));
        if self.imp().hidden.replace(hidden) != hidden {
            self.queue_draw();
        }
    }
}
