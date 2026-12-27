//! What the files have in common that this program reads and changes: the line at their top, their categories, and how Nix
//! writes a name.

use std::ops::Range;

use rnix::{
    SyntaxKind, SyntaxNode,
    ast::{AstNode, InterpolPart, Str},
};

use super::explain::Problem;

/// A remark that is longer is no name of a category.
pub const LONGEST: usize = 40;

/// Whether a text has this line at its top, where only remarks stand.
pub fn has_mark(mark: &str, text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .take_while(|line| line.is_empty() || line.starts_with('#'))
        .any(|line| line == mark)
}

pub fn range(node: &SyntaxNode) -> Range<usize> {
    node.text_range().into()
}

pub fn is_binding(node: &SyntaxNode) -> bool {
    node.kind() == SyntaxKind::NODE_ATTRPATH_VALUE
}

/// A short remark is the name of a category if there is an empty line above it, or the start of what it stands in. A
/// line that somebody has put aside is none.
pub fn heading<'a>(text: &'a str, place: &Range<usize>) -> Option<&'a str> {
    let name = text[place.clone()].strip_prefix('#')?.trim_start_matches('#').trim();
    let above = text[..place.start].trim_end();
    let breaks = text[above.len()..place.start].matches('\n').count();
    let is_name = !name.is_empty() && name.chars().count() <= LONGEST && !name.ends_with(';');
    (is_name && (breaks > 1 || breaks == 1 && above.ends_with(['[', '{']))).then_some(name)
}

/// One part of a name the way Nix reads it. What needs quotes gets them.
pub fn part(name: &str) -> String {
    const WORDS: [&str; 10] = ["if", "then", "else", "assert", "with", "let", "in", "rec", "inherit", "or"];
    let starts_well = name.starts_with(|letter: char| letter.is_ascii_alphabetic() || letter == '_');
    let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "_-'".contains(letter);
    let is_word = starts_well && name.chars().all(is_plain) && !WORDS.contains(&name);
    if is_word { name.into() } else { format!("\"{name}\"") }
}

/// Says where a file cannot be read.
pub fn mistake(file: &str, text: &str, error: &str) -> Problem {
    // The parser names the place by its distance from the start: "unexpected token at 12..13".
    let digits = |word: &str| word.split("..").next().and_then(|start| start.parse::<usize>().ok());
    let start = error.split([' ', ',']).find_map(digits);
    let number = start.map(|start| text.bytes().take(start).filter(|byte| *byte == b'\n').count());
    let problem = Problem::new(format!("{file} has a mistake"), "Correct the file, then try again.");
    let problem = match number {
        Some(number) => problem
            .because(format!("Line {} cannot be read.", number + 1))
            .showing(text.lines().nth(number).unwrap_or_default().trim()),
        None => problem.because("It ends too early, or a bracket is missing."),
    };
    problem.after_change()
}

/// A text in quotes, if nothing else is worked into it.
pub fn plain_text(node: &SyntaxNode) -> Option<String> {
    // Those between two pairs of quotes have many lines, and are no names.
    let text = of_kind::<Str>(node).filter(|_| node.text().to_string().starts_with('"'))?;
    match text.normalized_parts().as_mut_slice() {
        [] => Some(String::new()),
        [InterpolPart::Literal(text)] => Some(std::mem::take(text)),
        _ => None,
    }
}

/// The way to `cast` that needs nothing else than `rnix`.
fn of_kind<T: AstNode>(node: &SyntaxNode) -> Option<T> {
    T::cast(node.clone())
}
