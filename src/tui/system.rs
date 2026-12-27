//! The switches of the configuration.

use ratatui::{Frame, crossterm::event::KeyEvent, layout::Rect, text::Line};

use super::{
    app::App,
    list::List,
    look::{self, DIM},
};
use crate::{engine::switches::Value, view::system};

pub const NARROW: u16 = 0;

#[derive(Default)]
pub struct State {
    list: List,
}

pub fn draw(app: &mut App, frame: &mut Frame, area: Rect) {
    let inside = look::pane(frame, area, "System", "");
    app.system.list.set(&[]);
    frame.render_widget(Line::styled("Nothing to choose here yet.", DIM), inside);
}

pub fn says(_: &App, key: &str, value: &Value) -> String {
    system::says(key, value)
}

pub fn hints(_: &App) -> Vec<(&'static str, &'static str)> {
    Vec::new()
}

pub fn key(app: &mut App, key: KeyEvent) -> bool {
    app.system.list.key(key)
}
