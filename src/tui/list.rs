//! A list of rows. One of them is chosen, and stays so while others come and go.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame, crossterm,
    layout::Rect,
    style::Color,
    text::{Line, Span},
    widgets::Paragraph,
};

use super::look::{self, CHOSEN, DIM, STRONG};

pub struct Row {
    /// Nothing for the name of a group, which nobody can choose.
    pub key: Option<String>,
    pub line: Line<'static>,
    /// Stands at the right end.
    pub aside: Span<'static>,
}

impl Row {
    pub fn new(key: impl Into<String>, line: Line<'static>, aside: Span<'static>) -> Self {
        Self { key: Some(key.into()), line, aside }
    }

    /// The name of a group, with the number of rows below it.
    pub fn title(name: &str, count: usize) -> Self {
        let line = Line::from(Span::styled(name.to_string(), STRONG));
        let aside = if count > 0 { count.to_string() } else { String::new() };
        Self { key: None, line, aside: Span::styled(aside, DIM) }
    }

    pub fn gap() -> Self {
        Self { key: None, line: Line::default(), aside: Span::default() }
    }
}

#[derive(Default)]
pub struct List {
    pub chosen: Option<String>,
    /// The first row that can be seen.
    top: usize,
    /// How many rows there was room for the last time.
    room: usize,
    /// The keys in their order, `None` for what cannot be chosen.
    keys: Vec<Option<String>>,
}

impl List {
    /// Says which rows there are. If the chosen one is gone, the next one takes its place.
    pub fn set(&mut self, rows: &[Row]) {
        let before = self.at();
        self.keys = rows.iter().map(|row| row.key.clone()).collect();
        if self.at().is_none() {
            let from = before.unwrap_or(0).min(self.keys.len());
            let next = self.keys[from..].iter().flatten().next();
            self.chosen = next.or_else(|| self.keys[..from].iter().flatten().next_back()).cloned();
        }
    }

    fn at(&self) -> Option<usize> {
        self.keys.iter().position(|key| key.is_some() && *key == self.chosen)
    }

    /// Goes back to the start, for a list that is about something else now.
    pub fn restart(&mut self) {
        (self.chosen, self.top) = (None, 0);
    }

    /// Whether the key was for the list.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let page = self.room.saturating_sub(1).max(1) as isize;
        let step = match key.code {
            KeyCode::Up | KeyCode::Char('k') => -1,
            KeyCode::Down | KeyCode::Char('j') => 1,
            KeyCode::PageUp => -page,
            KeyCode::PageDown => page,
            KeyCode::Home => isize::MIN,
            KeyCode::End => isize::MAX,
            _ => return false,
        };
        self.go(step);
        true
    }

    fn go(&mut self, step: isize) {
        let choices: Vec<usize> = (0..self.keys.len()).filter(|at| self.keys[*at].is_some()).collect();
        let Some(last) = choices.len().checked_sub(1) else { return };
        let now = self.at().and_then(|at| choices.iter().position(|one| *one == at)).unwrap_or(0);
        let next = now.saturating_add_signed(step).min(last);
        self.chosen.clone_from(&self.keys[choices[next]]);
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, rows: &[Row]) {
        self.set(rows);
        self.room = usize::from(area.height);
        let at = self.at().unwrap_or(0);
        // The name of its group stays in sight as well.
        let first = if at > 0 && self.keys.get(at - 1).is_some_and(Option::is_none) { at - 1 } else { at };
        let most = rows.len().saturating_sub(self.room);
        self.top = self.top.min(first).max((at + 1).saturating_sub(self.room)).min(most);
        for (row, y) in rows.iter().skip(self.top).zip(area.y..area.bottom()) {
            let is_chosen = row.key.is_some() && row.key == self.chosen;
            let place = Rect { y, height: 1, ..area };
            let aside = u16::try_from(row.aside.width()).unwrap_or(0).min(area.width);
            let mut spans = row.line.spans.clone();
            if row.key.is_none() && row.line.width() > 0 {
                let rest = usize::from(area.width).saturating_sub(row.line.width() + row.aside.width() + 2);
                spans.push(Span::styled(format!(" {} ", "─".repeat(rest)), DIM));
            }
            // What stands at the right is never pushed away.
            let gap = if aside > 0 && row.key.is_some() { aside + 2 } else { 0 };
            let room = Rect { width: area.width.saturating_sub(gap), ..place };
            frame.render_widget(Paragraph::new(Line::from(spans)), room);
            if aside > 0 {
                let place = Rect { x: area.right() - aside, width: aside, ..place };
                frame.render_widget(Paragraph::new(Line::from(row.aside.clone())), place);
            }
            if is_chosen {
                let wide = Rect { x: area.x.saturating_sub(1), width: area.width + 2, ..place };
                // In one color, whatever the parts of the row have.
                frame.buffer_mut().set_style(wide, CHOSEN.fg(Color::Reset).bg(Color::Reset));
            }
        }
        self.mark(frame, area, rows.len());
    }

    /// Shows at the right edge where in a long list this is.
    fn mark(&self, frame: &mut Frame, area: Rect, count: usize) {
        if count <= self.room || self.room == 0 {
            return;
        }
        let height = (self.room * self.room / count).max(1);
        let start = self.top * (self.room - height) / (count - self.room);
        for at in start..start + height {
            let place = (area.right() + 1, area.y + u16::try_from(at).unwrap_or(0));
            if let Some(cell) = frame.buffer_mut().cell_mut(place) {
                cell.set_symbol("┃").set_style(look::NORMAL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(names: &[&str]) -> Vec<Row> {
        let row = |name: &&str| match name.strip_prefix('#') {
            Some(title) => Row::title(title, 1),
            None => Row::new(*name, Line::raw(name.to_string()), Span::default()),
        };
        names.iter().map(row).collect()
    }

    #[test]
    fn what_is_chosen_stays() {
        let mut list = List::default();
        list.set(&rows(&["#a", "1", "2", "#b", "3"]));
        assert_eq!(list.chosen.as_deref(), Some("1"));
        list.go(2);
        assert_eq!(list.chosen.as_deref(), Some("3"));
        list.set(&rows(&["#a", "0", "1", "2", "#b", "3"]));
        assert_eq!(list.chosen.as_deref(), Some("3"));
        // The next one takes the place of one that is gone, or the last one.
        list.set(&rows(&["#a", "0", "1"]));
        assert_eq!(list.chosen.as_deref(), Some("1"));
        list.go(isize::MIN);
        list.set(&rows(&["#a", "1"]));
        assert_eq!(list.chosen.as_deref(), Some("1"));
        list.set(&[]);
        list.go(1);
        assert_eq!(list.chosen, None);
    }
}
