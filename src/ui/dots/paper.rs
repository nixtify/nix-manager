//! What has changed in files, as one text with colors. It can be selected and copied, and goes on in the next line where
//! it is too long.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};

use gtk::{glib::translate::IntoGlib, pango, prelude::*};

use super::{
    super::{
        look, style,
        widgets::{px, set_class},
        words,
    },
    footer::source,
    look::{Sheet, Way},
};
use crate::engine::dots::{Kind, Piece, Side};

/// Lines of one file. What comes after them is only counted.
const MOST_LINES: usize = 200;
/// Letters in one line. Some programs write everything into a single one, and GTK would need seconds for that.
const MOST_LETTERS: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ink {
    /// The name of a file, at the start of what has changed in it.
    Name,
    Note,
    Same,
    Added,
    Removed,
}

impl Ink {
    const ALL: [Self; 5] = [Self::Name, Self::Note, Self::Same, Self::Added, Self::Removed];

    fn tag(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Note => "note",
            Self::Same => "same",
            Self::Added => "added",
            Self::Removed => "removed",
        }
    }
}

type Text = Vec<(Ink, String)>;

pub struct Paper {
    pub view: gtk::TextView,
    shows: RefCell<Text>,
}

impl Paper {
    pub fn new() -> Self {
        let view = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .css_classes(["paper", "mono"])
            .left_margin(px(style::INSET))
            .right_margin(px(style::INSET))
            .pixels_above_lines(px(style::AIR.0))
            .pixels_below_lines(px(style::AIR.0))
            .build();
        view.update_property(&[gtk::accessible::Property::Label("What has changed")]);
        let paper = Self { view, shows: RefCell::default() };
        let table = paper.view.buffer().tag_table();
        for ink in Ink::ALL {
            table.add(&gtk::TextTag::new(Some(ink.tag())));
        }
        paper.dye();
        paper
    }

    /// Takes the colors of the theme, which text has to be told.
    pub fn dye(&self) {
        let table = self.view.buffer().tag_table();
        let palette = &look().palette;
        for ink in Ink::ALL {
            let Some(tag) = table.lookup(ink.tag()) else { continue };
            let color = match ink {
                Ink::Name => palette.on_surface,
                Ink::Note | Ink::Same => palette.on_surface_variant,
                Ink::Added => palette.tertiary,
                Ink::Removed => palette.error,
            };
            tag.set_foreground_rgba(Some(&color.rgba(1.0)));
            match ink {
                Ink::Name => {
                    tag.set_weight(pango::Weight::Semibold.into_glib());
                    tag.set_pixels_above_lines(px(style::AIR.1));
                }
                Ink::Added => tag.set_paragraph_background_rgba(Some(&color.rgba(style::TINTS.0))),
                Ink::Removed => tag.set_paragraph_background_rgba(Some(&color.rgba(style::TINTS.1))),
                Ink::Note | Ink::Same => {}
            }
            if matches!(ink, Ink::Added | Ink::Removed | Ink::Same) {
                // A line that goes on begins below its text and not below its sign.
                tag.set_indent(-px(style::SIGN));
            }
        }
    }

    /// Writes only what is different, so that the position and what is selected stay.
    pub fn show(&self, sheets: &[Sheet], rest: usize) {
        let text = write(sheets, rest);
        if *self.shows.borrow() == text {
            return;
        }
        let buffer = self.view.buffer();
        buffer.set_text("");
        let mut end = buffer.end_iter();
        for (ink, words) in &text {
            buffer.insert_with_tags_by_name(&mut end, words, &[ink.tag()]);
        }
        self.shows.replace(text);
        set_class(&self.view, "other", !self.view.has_css_class("other"));
    }
}

fn write(sheets: &[Sheet], rest: usize) -> Text {
    let mut text = Text::new();
    for sheet in sheets {
        text.push((Ink::Name, inside(&sheet.change.path)));
        text.push((Ink::Note, format!("  {}\n", about(sheet))));
        write_lines(&mut text, sheet);
    }
    if rest > 0 {
        text.push((Ink::Name, format!("and {}\n", words::count(rest, "more file"))));
    }
    // Without the last end of a line, there is no empty one below the text.
    if let Some((_, last)) = text.last_mut() {
        last.pop();
    }
    text
}

/// A path without the folder that it is about.
fn inside(path: &Path) -> String {
    let inside: PathBuf = path.iter().skip(1).collect();
    if inside.as_os_str().is_empty() { path } else { &inside }.display().to_string()
}

/// What happened with a file, where, when and how much of it.
fn about(sheet: &Sheet) -> String {
    let change = &sheet.change;
    let place = match sheet.way {
        Way::Here => "here".to_string(),
        Way::There => match source(std::slice::from_ref(change)).strip_prefix("from ") {
            Some("others") | None => "on another computer".into(),
            Some(name) => format!("on {name}"),
        },
        Way::Back => String::new(),
    };
    let what = match (sheet.way, change.kind()) {
        (Way::Back, Kind::Added) => "comes back",
        (Way::Back, Kind::Changed) => "changes back",
        (Way::Back, Kind::Removed) => "goes away",
        (_, Kind::Added) => "new",
        (_, Kind::Changed) => "changed",
        // For the others it is deleted.
        (_, Kind::Removed) if change.is_kept => "taken out",
        (_, Kind::Removed) => "deleted",
    };
    let mut parts = vec![format!("{what} {place}").trim_end().to_string()];
    if let Some(time) = change.time.filter(|_| sheet.way != Way::Back) {
        parts.push(words::ago(time));
    }
    let (before, after) = change.sizes;
    parts.push(match (change.lines, change.kind()) {
        (Some((came, went)), _) => signs(came, went),
        (None, Kind::Added) => words::size(after),
        (None, Kind::Removed) => words::size(before),
        (None, Kind::Changed) => format!("{} before, {} now", words::size(before), words::size(after)),
    });
    if change.is_too_large {
        parts.push("too large to be sent".into());
    }
    if change.is_kept {
        let is_back = sheet.way == Way::Back;
        parts.push(if is_back { "in place of the one here" } else { "stays on this computer only" }.into());
    }
    parts.retain(|part| !part.is_empty());
    parts.join(", ")
}

/// "+3 −1"
fn signs(came: usize, went: usize) -> String {
    let part = |sign: &str, count: usize| (count > 0).then(|| format!("{sign}{count}"));
    part("+", came).into_iter().chain(part("−", went)).collect::<Vec<_>>().join(" ")
}

fn write_lines(text: &mut Text, sheet: &Sheet) {
    let pieces: &[Piece] = sheet.pieces.as_deref().unwrap_or_default();
    let mut left = MOST_LINES;
    for piece in pieces {
        if left == 0 {
            break;
        }
        let start = piece.starts.1.max(piece.starts.0);
        if start > 1 {
            text.push((Ink::Note, format!("  line {start}\n")));
        }
        for (side, line) in piece.lines.iter().take(left) {
            let (ink, sign) = match side {
                Side::Both => (Ink::Same, ' '),
                Side::Added => (Ink::Added, '+'),
                Side::Removed => (Ink::Removed, '−'),
            };
            text.push((ink, format!("{sign} {}\n", short(line))));
        }
        left = left.saturating_sub(piece.lines.len());
    }
    let hidden = hidden(sheet, pieces);
    if hidden > 0 {
        text.push((Ink::Note, format!("  and {}\n", words::count(hidden, "more line"))));
    }
}

/// How many lines there are after those that are shown. The engine stops reading at some point as well, but knows how
/// many lines have changed.
fn hidden(sheet: &Sheet, pieces: &[Piece]) -> usize {
    let lines = || pieces.iter().flat_map(|piece| &piece.lines);
    let known = lines().count().saturating_sub(MOST_LINES);
    let shown = lines().take(MOST_LINES).filter(|(side, _)| *side != Side::Both).count();
    let changed = sheet.change.lines.map_or(0, |(came, went)| came + went);
    known.max(changed.saturating_sub(shown))
}

/// A line that fits, with spaces that are as wide everywhere.
fn short(line: &str) -> String {
    let mut short: String = line.chars().take(MOST_LETTERS).collect();
    if short.len() < line.len() {
        short.push('…');
    }
    short.replace('\t', "    ")
}

#[cfg(test)]
mod tests {
    use super::{super::look::sample, *};
    use crate::engine::dots::Source;

    fn sheet(way: Way, lines: &[(Side, &str)]) -> Sheet {
        let lines = lines.iter().map(|(side, line)| (*side, line.to_string())).collect();
        let pieces = Some(vec![Piece { starts: (3, 3), lines }]);
        Sheet { change: sample("app/config", Some("laptop")), way, pieces, is_torn: false }
    }

    fn plain(sheets: &[Sheet], rest: usize) -> String {
        write(sheets, rest).into_iter().map(|(_, words)| words).collect()
    }

    #[test]
    fn a_change_reads_like_a_text() {
        let lines = [(Side::Both, "a"), (Side::Removed, "b"), (Side::Added, "\tc")];
        let text = plain(&[sheet(Way::There, &lines)], 2);
        assert_eq!(text, "config  changed on laptop, +1 −1\n  line 3\n  a\n− b\n+     c\nand 2 more files");
        assert_eq!(plain(&[], 0), "");
    }

    #[test]
    fn what_happened_is_said_in_words() {
        let mut one = sheet(Way::Here, &[]);
        assert_eq!(about(&one), "changed here, +1 −1");
        one.way = Way::Back;
        assert_eq!(about(&one), "changes back, +1 −1");
        (one.change.before, one.change.lines) = (None, None);
        assert_eq!(about(&one), "comes back, 12 bytes");
        (one.change.before, one.change.after) = (Some(Source::File), None);
        assert_eq!(about(&one), "goes away, 10 bytes");
        (one.change.after, one.change.is_too_large, one.way) = (Some(Source::File), true, Way::Here);
        assert_eq!(about(&one), "changed here, 10 bytes before, 12 bytes now, too large to be sent");
        (one.way, one.change.by) = (Way::There, None);
        assert!(about(&one).starts_with("changed on another computer"));
        (one.change.is_too_large, one.change.is_kept) = (false, true);
        (one.way, one.change.after) = (Way::Here, None);
        assert_eq!(about(&one), "taken out here, 10 bytes, stays on this computer only");
        (one.way, one.change.before, one.change.after) = (Way::Back, None, Some(Source::File));
        assert_eq!(about(&one), "comes back, 12 bytes, in place of the one here");
    }

    #[test]
    fn what_is_too_long_is_counted() {
        let many = vec![(Side::Added, "x"); MOST_LINES + 7];
        let mut long = sheet(Way::Here, &many);
        long.change.lines = Some((MOST_LINES + 7, 0));
        assert!(plain(&[long.clone()], 0).ends_with("\n  and 7 more lines"));
        // The engine has read less than there is.
        long.change.lines = Some((900, 0));
        assert!(plain(&[long], 0).ends_with(&format!("\n  and {} more lines", 900 - MOST_LINES)));
        let line = short(&"ä".repeat(MOST_LETTERS + 1));
        assert_eq!((line.chars().count(), line.ends_with('…')), (MOST_LETTERS + 1, true));
        assert_eq!(short("short"), "short");
    }
}
