//! Writes down where the parts of the window are, to prove that nothing moves that should not. Only in debug builds.

use std::{
    cell::RefCell, collections::BTreeMap, fmt::Write as _, fs::File, io::Write as _, rc::Rc, time::Instant,
};

use gtk::prelude::*;

/// The file that `NIX_MANAGER_PLACES` names. There is a line for each part that is somewhere else than before, that has
/// come or that is gone, after every picture of the window.
const PLACES: &str = "NIX_MANAGER_PLACES";

/// Left, top, width and height, in logical pixels from the corner of the window.
type Place = [i32; 4];

/// Starts writing, if somebody has asked for it.
pub fn watch(window: &gtk::ApplicationWindow) {
    let Some(file) = std::env::var_os(PLACES) else { return };
    let Ok(file) = File::options().create(true).append(true).open(file) else { return };
    let (start, before) = (Instant::now(), RefCell::default());
    let watched = window.downgrade();
    let write = Rc::new(move || {
        let Some(window) = watched.upgrade() else { return };
        let mut now = BTreeMap::new();
        find(window.upcast_ref(), window.upcast_ref(), &mut now);
        let lines = changes(&before.borrow(), &now);
        if !lines.is_empty() {
            let _ = write!(&file, "{:.2} s\n{lines}", start.elapsed().as_secs_f64());
        }
        before.replace(now);
    });
    window.connect_realize(move |window| {
        let write = Rc::clone(&write);
        if let Some(clock) = window.frame_clock() {
            clock.connect_after_paint(move |_| write());
        }
    });
}

/// Every part that has a name of its own. The names that GTK gives start with a capital letter.
fn find(widget: &gtk::Widget, window: &gtk::Widget, places: &mut BTreeMap<String, Place>) {
    if !widget.is_mapped() {
        return;
    }
    let name = widget.widget_name();
    if name.starts_with(|letter: char| letter.is_lowercase())
        && let Some(bounds) = widget.compute_bounds(window)
    {
        let edges = [bounds.x(), bounds.y(), bounds.width(), bounds.height()];
        places.insert(name.into(), edges.map(|edge| edge.round() as i32));
    }
    std::iter::successors(widget.first_child(), WidgetExt::next_sibling)
        .for_each(|child| find(&child, window, places));
}

fn changes(before: &BTreeMap<String, Place>, now: &BTreeMap<String, Place>) -> String {
    let mut lines = String::new();
    for (name, place) in now.iter().filter(|(name, place)| before.get(*name) != Some(place)) {
        let [x, y, width, height] = place;
        let _ = writeln!(lines, "  {name}: {x},{y} {width}x{height}");
    }
    for name in before.keys().filter(|name| !now.contains_key(*name)) {
        let _ = writeln!(lines, "  {name}: gone");
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_different() {
        let before = BTreeMap::from([("bar".to_string(), [0, 9, 9, 1]), ("title".into(), [1, 1, 5, 2])]);
        let now = BTreeMap::from([("bar".to_string(), [0, 9, 9, 1]), ("row".into(), [1, 4, 5, 2])]);
        assert_eq!(changes(&before, &now), "  row: 1,4 5x2\n  title: gone\n");
        assert_eq!(changes(&now, &now), "");
    }
}
