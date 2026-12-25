//! Panes in two columns, or below each other where two would be too narrow.

use std::cell::RefCell;

use gtk::{Orientation, gdk, glib, prelude::*, subclass::prelude::*};

use super::super::{style, widgets::px};

/// How wide the whole has to be at 100% for two columns.
const TWO: f32 = 980.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Columns(pub(super) RefCell<Vec<(gtk::Widget, Side)>>);

    #[glib::object_subclass]
    impl ObjectSubclass for Columns {
        const NAME: &'static str = "NixManagerColumns";
        type Type = super::Columns;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Columns {
        fn dispose(&self) {
            self.0.take().into_iter().for_each(|(pane, _)| pane.unparent());
        }
    }

    impl WidgetImpl for Columns {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: Orientation, size: i32) -> (i32, i32, i32, i32) {
            let wide = |(pane, _): &(gtk::Widget, Side)| pane.measure(Orientation::Horizontal, -1).0;
            let least = self.0.borrow().iter().map(wide).max().unwrap_or(0);
            if orientation == Orientation::Horizontal {
                return (least, least, -1, -1);
            }
            // Without a width, the question is how low it can get.
            let places = self.places(if size < 0 { 2 * px(TWO) } else { size.max(least) });
            let tall = places.iter().map(|(_, place)| place.y() + place.height()).max().unwrap_or(0);
            (tall, tall, -1, -1)
        }

        fn size_allocate(&self, width: i32, _: i32, _: i32) {
            for (pane, place) in self.places(width) {
                pane.size_allocate(&place, -1);
            }
        }
    }

    impl Columns {
        /// Each pane is as tall as it wants to be. Its side is always the same, so that it stays there when another one
        /// grows.
        fn places(&self, width: i32) -> Vec<(gtk::Widget, gdk::Rectangle)> {
            let gap = px(style::GAP);
            let is_two = width >= px(TWO);
            let wide = if is_two { (width - gap) / 2 } else { width };
            let (mut left, mut right) = (0, 0);
            let place = |(pane, side): &(gtk::Widget, Side)| {
                let is_right = is_two && *side == Side::Right;
                let (x, top) = if is_right { (width - wide, &mut right) } else { (0, &mut left) };
                let tall = pane.measure(Orientation::Vertical, wide).1;
                let place = gdk::Rectangle::new(x, *top, wide, tall);
                *top += tall + gap;
                (pane.clone(), place)
            };
            self.0.borrow().iter().map(place).collect()
        }
    }
}

glib::wrapper! {
    pub struct Columns(ObjectSubclass<imp::Columns>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Columns {
    pub fn new() -> Self {
        glib::Object::new()
    }

    /// Adds a pane below the others. In a single column they stand in the order of these calls, and the keyboard always
    /// goes through them in that order.
    pub fn add(&self, side: Side, pane: &impl IsA<gtk::Widget>) {
        pane.set_parent(self);
        self.imp().0.borrow_mut().push((pane.clone().upcast(), side));
    }
}
