//! A picture that fits into its place, whatever its shape is, and that another one can take the place of.

use gtk::{gdk, glib, prelude::*, subclass::prelude::*};

use super::super::{
    motion,
    widgets::{icon, px},
};

/// Seconds until one picture is another one.
const CHANGE: f64 = 0.14;

/// The room that a picture has, at 100%.
#[derive(Clone, Copy, Debug)]
pub enum Room {
    Square(f32),
    /// As wide as its place and as tall as a monitor would be, up to this height. Nearly all screenshots have this shape.
    Wide(f32),
}

mod imp {
    use std::cell::{Cell, RefCell};

    use gtk::{Orientation, graphene, gsk};

    use super::*;

    #[derive(Default)]
    pub struct Picture {
        pub(super) room: Cell<Option<Room>>,
        pub(super) now: RefCell<Option<gdk::Texture>>,
        pub(super) before: RefCell<Option<gdk::Texture>>,
        /// How much of the new one is there, from 0 to 1.
        pub(super) arrived: Cell<f64>,
        /// Stands there without a picture.
        pub(super) nothing: RefCell<Option<gtk::Widget>>,
        /// How much of its color is left.
        pub(super) color: Cell<f32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Picture {
        const NAME: &'static str = "NixManagerPicture";
        type Type = super::Picture;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("picture");
        }
    }

    impl ObjectImpl for Picture {
        fn dispose(&self) {
            if let Some(nothing) = self.nothing.take() {
                nothing.unparent();
            }
        }
    }

    impl WidgetImpl for Picture {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: Orientation, size: i32) -> (i32, i32, i32, i32) {
            let (least, wanted) = match (self.room.get(), orientation) {
                (Some(Room::Square(side)), _) => (px(side), px(side)),
                (Some(Room::Wide(tall)), Orientation::Horizontal) => (0, wide(px(tall))),
                (Some(Room::Wide(most)), _) if size < 0 => (0, px(most)),
                (Some(Room::Wide(most)), _) => {
                    let tall = px(most).min(tall(size));
                    (tall, tall)
                }
                (None, _) => (0, 0),
            };
            (least, wanted, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            if let Some(nothing) = &*self.nothing.borrow() {
                nothing.measure(Orientation::Horizontal, -1);
                nothing.size_allocate(&gtk::Allocation::new(0, 0, width, height), -1);
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let arrived = self.arrived.get();
            if arrived < 1.0 {
                snapshot.push_cross_fade(arrived);
                self.draw(self.before.borrow().as_ref(), snapshot);
                snapshot.pop();
            }
            self.draw(self.now.borrow().as_ref(), snapshot);
            if arrived < 1.0 {
                snapshot.pop();
            }
        }
    }

    impl Picture {
        fn draw(&self, picture: Option<&gdk::Texture>, snapshot: &gtk::Snapshot) {
            let own = self.obj();
            let Some(picture) = picture else {
                if let Some(nothing) = &*self.nothing.borrow() {
                    own.snapshot_child(nothing, snapshot);
                }
                return;
            };
            let place = fit((picture.width(), picture.height()), (own.width(), own.height()));
            let color = self.color.get();
            if color < 1.0 {
                snapshot.push_color_matrix(&faded(color), &graphene::Vec4::zero());
            }
            snapshot.append_scaled_texture(picture, gsk::ScalingFilter::Trilinear, &place);
            if color < 1.0 {
                snapshot.pop();
            }
        }
    }

    /// Takes a part of the color away and leaves how bright it is.
    fn faded(color: f32) -> graphene::Matrix {
        let gray = [0.2126, 0.7152, 0.0722].map(|part| part * (1.0 - color));
        let row = |at: usize| {
            let mut row = [gray[at]; 4];
            row[at] += color;
            row[3] = 0.0;
            row
        };
        let [red, green, blue] = [row(0), row(1), row(2)];
        let whole = [red, green, blue, [0.0, 0.0, 0.0, 1.0]].concat();
        graphene::Matrix::from_float(whole.try_into().expect("four rows of four"))
    }
}

/// The height of a screenshot of this width, and the other way round.
fn tall(width: i32) -> i32 {
    (width * 9 + 8) / 16
}

fn wide(height: i32) -> i32 {
    (height * 16 + 4) / 9
}

/// The largest place in the middle that has the shape of the picture.
fn fit((width, height): (i32, i32), (most_wide, most_tall): (i32, i32)) -> gtk::graphene::Rect {
    let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let scale = (f64::from(most_wide) / width).min(f64::from(most_tall) / height);
    let (width, height) = ((width * scale).round(), (height * scale).round());
    let middle = |most: i32, length: f64| ((f64::from(most) - length) / 2.0).floor();
    let (x, y) = (middle(most_wide, width), middle(most_tall, height));
    gtk::graphene::Rect::new(x as f32, y as f32, width as f32, height as f32)
}

glib::wrapper! {
    pub struct Picture(ObjectSubclass<imp::Picture>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Picture {
    /// Without a picture there is this symbol, or nothing.
    pub fn new(room: Room, symbol: &str) -> Self {
        let picture: Self =
            glib::Object::builder().property("accessible-role", gtk::AccessibleRole::Presentation).build();
        let own = picture.imp();
        own.room.set(Some(room));
        own.arrived.set(1.0);
        own.color.set(1.0);
        if !symbol.is_empty() {
            let symbol = icon(symbol);
            symbol.set_halign(gtk::Align::Fill);
            symbol.set_valign(gtk::Align::Fill);
            symbol.set_parent(&picture);
            own.nothing.replace(Some(symbol.upcast()));
        }
        picture
    }

    /// How much of its color is left, from 0 to 1.
    pub fn set_color(&self, color: f32) {
        if self.imp().color.replace(color) != color {
            self.queue_draw();
        }
    }

    /// Shows another picture, or none. It takes a moment if somebody can see the one before.
    pub fn show(&self, picture: Option<gdk::Texture>, is_soft: bool) {
        let own = self.imp();
        if *own.now.borrow() == picture {
            return;
        }
        own.before.replace(own.now.replace(picture));
        self.queue_draw();
        if !is_soft || !self.is_mapped() || !motion::may_play(self) {
            own.arrived.set(1.0);
            return;
        }
        // One that is still on its way in only gets another goal.
        let is_moving = own.arrived.replace(0.0) < 1.0;
        if !is_moving {
            motion::run(self, |picture, passed| {
                let own = picture.imp();
                own.arrived.set((own.arrived.get() + passed / CHANGE).min(1.0));
                picture.queue_draw();
                own.arrived.get() < 1.0
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_fit() {
        let place = |picture, room| {
            let place = fit(picture, room);
            (place.x(), place.y(), place.width(), place.height())
        };
        assert_eq!(place((752, 423), (376, 300)), (0.0, 44.0, 376.0, 212.0));
        assert_eq!(place((100, 400), (160, 90)), (68.0, 0.0, 23.0, 90.0));
        assert_eq!(place((0, 0), (10, 10)), (0.0, 0.0, 10.0, 10.0));
        assert_eq!((tall(752), wide(423)), (423, 752));
    }
}
