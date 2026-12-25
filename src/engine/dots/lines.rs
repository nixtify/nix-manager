//! The text of a change, for a view with colors.

use std::{fs, io, os::unix::ffi::OsStrExt, path::Path};

use anyhow::Result;

use super::{
    CONFIG,
    changes::{Change, Source},
    git::Repo,
};

/// More lines than that nobody reads.
const MOST: usize = 3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// In both versions.
    Both,
    Added,
    Removed,
}

/// Lines that belong together. Everything between two pieces is the same in both versions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Piece {
    /// The number of the first line, before and after.
    pub starts: (usize, usize),
    pub lines: Vec<(Side, String)>,
}

/// How a file has changed. Nothing for a file that is not made of lines, or is too large to look at.
pub fn read(repo: &Repo, change: &Change) -> Result<Option<Vec<Piece>>> {
    if change.lines.is_none() {
        return Ok(None);
    }
    // Git compares what it knows, so it gets to know the file for a moment.
    let aside = repo.aside(false)?;
    let known = |source: &Option<Source>| match source {
        Some(Source::Blob(id)) => Ok(id.clone()),
        Some(Source::File) => aside.hash(&content(&repo.folder.join(CONFIG).join(&change.path))?),
        None => aside.hash(b""),
    };
    let start = ["diff", "--no-ext-diff", "--no-textconv", "--unified=3"];
    let (before, after) = (known(&change.before)?, known(&change.after)?);
    let arguments = [&start[..], &[&before, &after]].concat();
    Ok(Some(pieces(&String::from_utf8_lossy(&aside.read(&arguments, b"")?))))
}

/// What Git takes for the content: for a link, that is where it leads.
fn content(file: &Path) -> io::Result<Vec<u8>> {
    if file.is_symlink() { Ok(fs::read_link(file)?.as_os_str().as_bytes().into()) } else { fs::read(file) }
}

/// Takes apart what `git diff` says about one file.
fn pieces(text: &str) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    for line in text.split('\n').skip_while(|line| !line.starts_with("@@ ")).take(MOST) {
        let side = match line.as_bytes().first() {
            Some(b'@') => {
                pieces.extend(starts(line).map(|starts| Piece { starts, lines: Vec::new() }));
                continue;
            }
            Some(b'+') => Side::Added,
            Some(b'-') => Side::Removed,
            Some(b' ') => Side::Both,
            // "\ No newline at end of file", or the end of the text.
            _ => continue,
        };
        if let Some(piece) = pieces.last_mut() {
            piece.lines.push((side, line[1..].trim_end_matches('\r').into()));
        }
    }
    pieces
}

/// "@@ -3,7 +3,8 @@" → 3 and 3
fn starts(line: &str) -> Option<(usize, usize)> {
    let mut numbers = line.split(' ').skip(1).map(|part| part[1..].split(',').next()?.parse().ok());
    Some((numbers.next()??, numbers.next()??))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_is_taken_apart() {
        let text = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@ name\n one\n-two\n+too\n\
                    @@ -9 +9,2 @@\n--- nine\n+@@ no head\n+\n\\ No newline at end of file\n";
        let line = |side, text: &str| (side, text.to_string());
        assert_eq!(
            pieces(text),
            [
                Piece {
                    starts: (1, 1),
                    lines: vec![
                        line(Side::Both, "one"),
                        line(Side::Removed, "two"),
                        line(Side::Added, "too")
                    ]
                },
                Piece {
                    starts: (9, 9),
                    lines: vec![
                        line(Side::Removed, "-- nine"),
                        line(Side::Added, "@@ no head"),
                        line(Side::Added, "")
                    ]
                },
            ]
        );
    }
}
