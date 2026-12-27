//! How everything looks: the colors that the terminal has itself, frames with a title, and signs that every font knows.

use std::{env, sync::OnceLock};

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph},
};

/// A terminal without a desktop has few letters. Each of these stands for one that it does not know.
const PLAIN: [(&str, &str); 24] = [
    ("╭", "┌"),
    ("╮", "┐"),
    ("╰", "└"),
    ("╯", "┘"),
    ("●", "•"),
    ("○", "·"),
    ("✓", "√"),
    ("✗", "x"),
    ("…", "."),
    ("−", "-"),
    ("–", "-"),
    ("“", "\""),
    ("”", "\""),
    ("’", "'"),
    ("━", "▄"),
    ("╸", "▄"),
    ("⠋", "|"),
    ("⠙", "/"),
    ("⠹", "-"),
    ("⠸", "\\"),
    ("⠼", "|"),
    ("⠴", "/"),
    ("⠦", "-"),
    ("⠧", "\\"),
];
const TURNING: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];

pub const NORMAL: Style = Style::new();
pub const STRONG: Style = Style::new().add_modifier(Modifier::BOLD);
pub const DIM: Style = Style::new().fg(Color::DarkGray);
pub const GOOD: Style = Style::new().fg(Color::Green);
pub const BAD: Style = Style::new().fg(Color::Red);
pub const NEWS: Style = Style::new().fg(Color::Yellow);
/// What the keyboard is on.
pub const CHOSEN: Style = Style::new().add_modifier(Modifier::REVERSED);
/// How wide a text in several lines becomes, because longer lines are hard to read.
const QUIET: u16 = 72;

/// Whether this is the terminal of the kernel.
fn is_plain() -> bool {
    static PLAIN: OnceLock<bool> = OnceLock::new();
    *PLAIN.get_or_init(|| env::var("TERM").is_ok_and(|term| term == "linux"))
}

/// Writes what such a terminal can show.
pub fn simplify(buffer: &mut Buffer) {
    if !is_plain() {
        return;
    }
    for cell in &mut buffer.content {
        if let Some((_, plain)) = PLAIN.iter().find(|(sign, _)| *sign == cell.symbol()) {
            cell.set_symbol(plain);
        }
    }
}

/// A frame with its name in the upper line and something else at the right of it. The answer is the room inside.
pub fn pane(frame: &mut Frame, area: Rect, name: &str, aside: &str) -> Rect {
    let mut block = Block::bordered().border_type(BorderType::Rounded).border_style(DIM);
    block = block.title_top(Line::from(Span::styled(format!(" {name} "), STRONG)));
    if !aside.is_empty() {
        block = block.title_top(Line::from(Span::styled(format!(" {aside} "), DIM)).right_aligned());
    }
    let inside = block.inner(area);
    frame.render_widget(block, area);
    Rect { x: inside.x + 1, width: inside.width.saturating_sub(2), ..inside }
}

/// Puts a list beside its details. Below `narrow` columns only one of both is there.
pub fn sides(area: Rect, list: u16, narrow: u16, shows_details: bool) -> [Option<Rect>; 2] {
    if area.width >= narrow {
        let [left, right] = Layout::horizontal([Constraint::Max(list), Constraint::Fill(1)]).areas(area);
        [Some(left), Some(right)]
    } else if shows_details {
        [None, Some(area)]
    } else {
        [Some(area), None]
    }
}

/// Text in as many lines as it takes. A word that is too long goes on in the next one.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let mut word = word.to_string();
            if !line.is_empty() && wide(&line) + 1 + wide(&word) > width {
                lines.push(std::mem::take(&mut line));
            }
            while width > 1 && wide(&word) > width {
                let mut start = String::new();
                while let Some(letter) = word.chars().next().filter(|_| wide(&start) < width - 1) {
                    start.push(letter);
                    word.remove(0);
                }
                lines.push(start);
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(&word);
        }
        lines.push(line);
    }
    lines
}

/// Says why there is nothing to see. An empty text is an empty line.
pub fn quiet(frame: &mut Frame, area: Rect, texts: &[String]) {
    let lines = wrap(&texts.join("\n"), area.width.min(QUIET).into()).into_iter();
    text(frame, area, lines.map(|line| Line::styled(line, DIM)).collect(), 0);
}

/// How many columns a text takes.
pub fn wide(text: &str) -> usize {
    Span::raw(text).width()
}

/// Lines from this one on, as many as fit. The answer is the last line from which there would be more to see.
pub fn text(frame: &mut Frame, area: Rect, lines: Vec<Line>, from: usize) -> usize {
    let most = lines.len().saturating_sub(usize::from(area.height));
    let lines: Vec<Line> = lines.into_iter().skip(from.min(most)).collect();
    frame.render_widget(Paragraph::new(lines), area);
    most
}

/// A bar that is full up to here.
pub fn bar(width: u16, part: f64) -> Line<'static> {
    let full = (f64::from(width) * part.clamp(0.0, 1.0)).round() as usize;
    let rest = usize::from(width).saturating_sub(full);
    Line::from(vec![Span::raw("━".repeat(full)), Span::styled("━".repeat(rest), DIM)])
}

/// The sign of something that goes on. `beat` counts the pictures.
pub fn turning(beat: usize) -> &'static str {
    TURNING[beat % TURNING.len()]
}

/// So much of a text that it fits, with a sign that there was more.
pub fn cut(text: &str, width: usize) -> String {
    let is_long = wide(text) > width;
    if !is_long {
        return text.into();
    }
    let mut short = String::new();
    for letter in text.chars() {
        short.push(letter);
        if wide(&short) >= width {
            short.pop();
            break;
        }
    }
    short.truncate(short.trim_end().len());
    if width > 0 { format!("{short}…") } else { String::new() }
}

/// The same, filled up with room.
pub fn fit(text: &str, width: usize) -> String {
    let short = cut(text, width);
    let room = width.saturating_sub(wide(&short));
    format!("{short}{}", " ".repeat(room))
}

/// The part in the middle that a question gets.
pub fn middle(area: Rect, width: u16, height: u16) -> Rect {
    let (width, height) = (width.min(area.width), height.min(area.height));
    Rect { x: area.x + (area.width - width) / 2, y: area.y + (area.height - height) / 2, width, height }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_fit() {
        assert_eq!(
            (cut("firefox", 7), cut("firefox", 5), cut("a b c", 3)),
            ("firefox".into(), "fire…".into(), "a…".into())
        );
        assert_eq!((fit("mpv", 5), fit("firefox", 0)), ("mpv  ".into(), String::new()));
        assert_eq!(fit("日本語", 5), "日本…");
    }

    #[test]
    fn words_stay_whole_where_they_can() {
        assert_eq!(wrap("a player for\nmovies", 8), ["a player", "for", "movies"]);
        assert_eq!(wrap("one abcdefgh", 5), ["one", "abcd", "efgh"]);
        assert_eq!(wrap("one\n\ntwo", 9), ["one", "", "two"]);
        assert!(wrap("", 9).is_empty());
    }

    #[test]
    fn a_bar_is_as_long_as_its_room() {
        for part in [-1.0, 0.0, 0.5, 2.0] {
            assert_eq!(bar(9, part).width(), 9);
        }
    }
}
