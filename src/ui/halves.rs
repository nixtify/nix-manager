//! Panes in two columns, or below each other where two would be too narrow.

use std::cell::{Cell, RefCell};

use gtk::{Orientation, gdk, glib, prelude::*, subclass::prelude::*};

use super::{style, widgets::px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Halves {
        pub(super) panes: RefCell<Vec<(gtk::Widget, Side)>>,
        /// How wide the whole has to be at 100% for two columns.
        pub(super) two: Cell<f32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Halves {
        const NAME: &'static str = "NixManagerHalves";
        type Type = super::Halves;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Halves {
        fn dispose(&self) {
            self.obj().clear();
        }
    }

    impl WidgetImpl for Halves {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: Orientation, size: i32) -> (i32, i32, i32, i32) {
            let wide = |(pane, _): &(gtk::Widget, Side)| pane.measure(Orientation::Horizontal, -1).0;
            let least = self.panes.borrow().iter().map(wide).max().unwrap_or(0);
            if orientation == Orientation::Horizontal {
                return (least, least, -1, -1);
            }
            // Without a width, the question is how low it can get.
            let places = self.places(if size < 0 { 2 * px(self.two.get()) } else { size.max(least) });
            let tall = places.iter().map(|(_, place)| place.y() + place.height()).max().unwrap_or(0);
            (tall, tall, -1, -1)
        }

        fn size_allocate(&self, width: i32, _: i32, _: i32) {
            for (pane, place) in self.places(width) {
                pane.size_allocate(&place, -1);
            }
        }
    }

    impl Halves {
        /// Each pane is as tall as it wants to be. Its side is always the same, so that it stays there when another one
        /// grows.
        fn places(&self, width: i32) -> Vec<(gtk::Widget, gdk::Rectangle)> {
            let gap = px(style::GAP);
            let has_right = self.panes.borrow().iter().any(|(_, side)| *side == Side::Right);
            let is_two = has_right && width >= px(self.two.get());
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
            self.panes.borrow().iter().map(place).collect()
        }
    }
}

glib::wrapper! {
    pub struct Halves(ObjectSubclass<imp::Halves>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Halves {
    /// Two columns, if the whole is at least this wide at 100%.
    pub fn new(two: f32) -> Self {
        let halves: Self = glib::Object::new();
        halves.imp().two.set(two);
        halves
    }

    pub fn clear(&self) {
        self.imp().panes.take().into_iter().for_each(|(pane, _)| pane.unparent());
    }

    /// Adds a pane below the others. In a single column they stand in the order of these calls, and the keyboard always
    /// goes through them in that order.
    pub fn add(&self, side: Side, pane: &impl IsA<gtk::Widget>) {
        pane.set_parent(self);
        self.imp().panes.borrow_mut().push((pane.clone().upcast(), side));
    }
}
