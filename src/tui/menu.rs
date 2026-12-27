//! A question in the middle of the screen: one of several answers, or something to type.

use ratatui::{
    Frame,
    crossterm::event::{KeyCode, KeyEvent},
    layout::Rect,
    text::{Line, Span},
    widgets::Clear,
};

use super::{
    app::App,
    list::{List, Row},
    look::{self, BAD, DIM, STRONG},
};

/// Longer lines are hard to read.
const WIDTH: u16 = 72;
/// What an answer does stands behind it, and never ends in the middle if there is room.
const MOST: u16 = 110;

/// What happens with the answer.
type Then = Box<dyn FnOnce(&mut App, &str)>;

pub struct Menu {
    title: String,
    text: String,
    kind: Kind,
    then: Then,
}

enum Kind {
    Choose { list: List, answers: Vec<Answer> },
    Type(String),
}

/// Its name for the program, its text, and more about it.
pub struct Answer {
    name: String,
    text: String,
    hint: String,
}

impl Answer {
    pub fn new(name: impl Into<String>, text: impl Into<String>, hint: impl Into<String>) -> Self {
        Self { name: name.into(), text: text.into(), hint: hint.into() }
    }
}

impl Menu {
    pub fn choose(
        title: impl Into<String>,
        answers: Vec<Answer>,
        then: impl FnOnce(&mut App, &str) + 'static,
    ) -> Self {
        let kind = Kind::Choose { list: List::default(), answers };
        Self { title: title.into(), text: String::new(), kind, then: Box::new(then) }
    }

    pub fn type_in(title: impl Into<String>, then: impl FnOnce(&mut App, &str) + 'static) -> Self {
        Self {
            title: title.into(),
            text: String::new(),
            kind: Kind::Type(String::new()),
            then: Box::new(then),
        }
    }

    /// Asks before something is done that cannot be taken back. Enter alone does nothing.
    pub fn confirm(
        title: impl Into<String>,
        text: impl Into<String>,
        yes: &str,
        then: impl FnOnce(&mut App) + 'static,
    ) -> Self {
        let answers = vec![Answer::new("", "No", ""), Answer::new("yes", yes, "")];
        let menu = Self::choose(title, answers, |app, name| {
            if name == "yes" {
                then(app);
            }
        });
        menu.about(text)
    }

    pub fn about(self, text: impl Into<String>) -> Self {
        Self { text: text.into(), ..self }
    }

    /// The answer that is chosen at first.
    pub fn at(mut self, name: &str) -> Self {
        if let Kind::Choose { list, .. } = &mut self.kind {
            list.chosen = Some(name.into());
        }
        self
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let answers = match &self.kind {
            Kind::Choose { answers, .. } => answers.as_slice(),
            Kind::Type(_) => &[],
        };
        let wide = answers.iter().map(|one| look::wide(&one.text) + look::wide(&one.hint) + 6).max();
        let wide = u16::try_from(wide.unwrap_or(0)).unwrap_or(0).clamp(WIDTH, MOST);
        let width = wide.min(area.width.saturating_sub(4));
        let inside = usize::from(width.saturating_sub(4));
        let text = look::wrap(&self.text, inside);
        let rows: Vec<Row> = match &self.kind {
            Kind::Choose { answers, .. } => answers.iter().map(|answer| answer.row(inside)).collect(),
            Kind::Type(_) => Vec::new(),
        };
        let above = if text.is_empty() { 0 } else { text.len() + 1 };
        let height = u16::try_from(above + rows.len().max(1) + 2).unwrap_or(u16::MAX);
        let place = look::middle(area, width, height.min(area.height.saturating_sub(2)));
        frame.render_widget(Clear, place);
        let inside = look::pane(frame, place, &self.title, "");
        look::text(frame, inside, text.into_iter().map(Line::raw).collect(), 0);
        let above = u16::try_from(above).unwrap_or(0).min(inside.height);
        let below = Rect { y: inside.y + above, height: inside.height - above, ..inside };
        match &mut self.kind {
            Kind::Choose { list, .. } => list.draw(frame, below, &rows),
            Kind::Type(typed) => {
                field(frame, below, typed);
            }
        }
    }

    pub fn hints(&self) -> &'static [(&'static str, &'static str)] {
        match self.kind {
            Kind::Choose { .. } => &[("↑↓", "choose"), ("Enter", "take it"), ("Esc", "close")],
            Kind::Type(_) => &[("Enter", "take it"), ("Esc", "close")],
        }
    }

    /// Nothing is left of a menu that has its answer.
    pub fn key(mut self, app: &mut App, key: KeyEvent) -> Option<Self> {
        if key.code == KeyCode::Esc {
            return None;
        }
        match &mut self.kind {
            Kind::Choose { list, .. } => {
                if key.code == KeyCode::Enter {
                    let name = list.chosen.clone()?;
                    (self.then)(app, &name);
                    return None;
                }
                list.key(key);
            }
            Kind::Type(typed) => {
                if key.code == KeyCode::Enter {
                    let typed = typed.trim().to_string();
                    if !typed.is_empty() {
                        (self.then)(app, &typed);
                    }
                    return None;
                }
                edit(typed, key);
            }
        }
        Some(self)
    }
}

impl Answer {
    fn row(&self, width: usize) -> Row {
        let text = look::cut(&self.text, width);
        let room = width.saturating_sub(look::wide(&text) + 2);
        let hint = if room > 8 { look::cut(&self.hint, room) } else { String::new() };
        Row::new(
            &self.name,
            Line::from(vec![Span::raw(text), Span::styled(format!("  {hint}"), DIM)]),
            Span::default(),
        )
    }
}

/// Changes a text with the keyboard, and says whether the key was for that.
pub fn edit(text: &mut String, key: KeyEvent) -> bool {
    use ratatui::crossterm::event::KeyModifiers;
    match key.code {
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => text.clear(),
        KeyCode::Char('w') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            let end = text.trim_end().rfind(' ').map_or(0, |at| at + 1);
            text.truncate(end);
        }
        KeyCode::Char(letter) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
            text.push(letter);
        }
        KeyCode::Backspace => _ = text.pop(),
        _ => return false,
    }
    true
}

/// What somebody has typed so far, with the place where it goes on.
pub fn field(frame: &mut Frame, area: Rect, typed: &str) {
    let room = usize::from(area.width).saturating_sub(3);
    let long = look::wide(typed).saturating_sub(room);
    let shown: String = typed.chars().skip(long).collect();
    let line = Line::from(vec![Span::styled("> ", DIM), Span::styled(shown.clone(), STRONG)]);
    frame.render_widget(line, Rect { height: area.height.min(1), ..area });
    let at = u16::try_from(look::wide(&shown) + 2).unwrap_or(0);
    frame.set_cursor_position((area.x + at.min(area.width.saturating_sub(1)), area.y));
}

/// A remark of its own, in as many lines as it takes.
pub fn remark(text: &str, width: usize, is_bad: bool) -> Vec<Line<'static>> {
    let style = if is_bad { BAD } else { look::NEWS };
    let lines = look::wrap(text, width.saturating_sub(2)).into_iter().enumerate();
    lines
        .map(|(at, line)| {
            let sign = if at == 0 { "! " } else { "  " };
            Line::from(vec![Span::styled(sign, style), Span::styled(line, style)])
        })
        .collect()
}
