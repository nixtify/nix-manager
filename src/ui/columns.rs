//! A row of a table. All rows are as wide as each other, so their columns stand below each other. What matters less goes
//! away where there is no room for it.

use gtk::{glib, prelude::*, subclass::prelude::*};

use super::widgets::px;

/// How wide a column is, at 100%.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Width {
    Fixed(f32),
    /// As wide as what is in it.
    Own,
    /// Not more than this. The last one of them that has room takes everything that is left.
    UpTo(f32),
}

/// How wide a column is from which width of the row on.
type Steps = &'static [(f32, Width)];

mod imp {
    use std::cell::{Cell, RefCell};

    use gtk::{Orientation, glib, prelude::*, subclass::prelude::*};

    use super::{Steps, fitting, share};

    #[derive(Default)]
    pub struct Columns {
        pub(super) columns: RefCell<Vec<(Steps, gtk::Widget)>>,
        pub(super) spacing: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Columns {
        const NAME: &'static str = "NixManagerColumns";
        type Type = super::Columns;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Columns {
        fn dispose(&self) {
            for (_, widget) in self.columns.take() {
                widget.unparent();
            }
        }
    }

    impl WidgetImpl for Columns {
        fn measure(&self, orientation: Orientation, _: i32) -> (i32, i32, i32, i32) {
            let columns = self.columns.borrow();
            if orientation == Orientation::Horizontal {
                return (0, 0, -1, -1);
            }
            let tall = columns.iter().map(|(_, widget)| widget.measure(orientation, -1).1).max().unwrap_or(0);
            (tall, tall, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let columns = self.columns.borrow();
            let wanted: Vec<_> = columns.iter().map(|(steps, _)| fitting(steps, width)).collect();
            let own = |at: usize| columns[at].1.measure(Orientation::Horizontal, -1).1;
            let mut left = 0;
            for ((_, widget), share) in columns.iter().zip(share(&wanted, width, self.spacing.get(), own)) {
                widget.set_child_visible(share.is_some());
                if let Some(wide) = share {
                    // GTK complains about less than a widget needs, and cuts it off without that as well.
                    let least = widget.measure(Orientation::Horizontal, -1).0;
                    widget.size_allocate(&gtk::Allocation::new(left, 0, wide.max(least), height), -1);
                    left += if wide > 0 { wide + self.spacing.get() } else { 0 };
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct Columns(ObjectSubclass<imp::Columns>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Columns {
    pub fn new(spacing: f32) -> Self {
        let columns: Self =
            glib::Object::builder().property("accessible-role", gtk::AccessibleRole::ListItem).build();
        columns.imp().spacing.set(px(spacing));
        columns.set_overflow(gtk::Overflow::Hidden);
        columns
    }

    /// `steps` says how wide the column is from which width of the row on. Below the first one it is not there.
    pub fn add(&self, widget: &impl IsA<gtk::Widget>, steps: Steps) {
        widget.set_parent(self);
        self.imp().columns.borrow_mut().push((steps, widget.clone().upcast()));
    }
}

/// The last step of a column that has begun at this width.
fn fitting(steps: &[(f32, Width)], width: i32) -> Option<Width> {
    steps.iter().rev().find(|(from, _)| width >= px(*from)).map(|(_, width)| *width)
}

/// Gives every column its room. `None` for those that are not shown.
fn share(
    columns: &[Option<Width>],
    width: i32,
    spacing: i32,
    own: impl Fn(usize) -> i32,
) -> Vec<Option<i32>> {
    let mut shares: Vec<Option<i32>> = columns
        .iter()
        .enumerate()
        .map(|(at, column)| {
            column.map(|column| match column {
                Width::Fixed(wide) => px(wide),
                Width::Own => own(at),
                Width::UpTo(_) => 0,
            })
        })
        .collect();
    // Something with no width does not need the space beside it either.
    let is_seen = |(share, column): &(&Option<i32>, &Option<Width>)| {
        share.is_some_and(|share| share > 0) || matches!(column, Some(Width::UpTo(_)))
    };
    let seen = shares.iter().zip(columns).filter(is_seen).count() as i32;
    let taken = shares.iter().flatten().sum::<i32>() + spacing * (seen - 1).max(0);
    let mut rest = (width - taken).max(0);
    let flexible = |(at, column): (usize, &Option<Width>)| match column {
        Some(Width::UpTo(most)) => Some((at, *most)),
        _ => None,
    };
    let last = columns.iter().rposition(|column| matches!(column, Some(Width::UpTo(_))));
    for (at, most) in columns.iter().enumerate().filter_map(flexible) {
        let wide = if Some(at) == last { rest } else { rest.min(px(most)) };
        shares[at] = Some(wide);
        rest -= wide;
    }
    shares
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_has_its_room() {
        let shares = |is_wide: bool, width: i32| {
            let columns = [
                Some(Width::Fixed(100.0)),
                Some(Width::UpTo(200.0)),
                is_wide.then_some(Width::UpTo(f32::MAX)),
                Some(Width::Own),
            ];
            share(&columns, width, 10, |_| 40)
        };
        assert_eq!(shares(true, 600), [Some(100), Some(200), Some(230), Some(40)]);
        assert_eq!(shares(false, 600), [Some(100), Some(440), None, Some(40)]);
        // Too little for everything.
        assert_eq!(shares(false, 120), [Some(100), Some(0), None, Some(40)]);
        let columns = [Some(Width::UpTo(f32::MAX)), Some(Width::Own)];
        assert_eq!(share(&columns, 100, 10, |_| 0), [Some(100), Some(0)]);
    }

    #[test]
    fn a_column_changes_with_the_room() {
        let steps = [(300.0, Width::Own), (500.0, Width::Fixed(100.0))];
        assert_eq!(fitting(&steps, 299), None);
        assert_eq!(fitting(&steps, 300), Some(Width::Own));
        assert_eq!(fitting(&steps, 800), Some(Width::Fixed(100.0)));
    }
}
