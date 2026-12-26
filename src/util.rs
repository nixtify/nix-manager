//! Small helpers shared by the whole program.

use std::{
    borrow::Cow,
    fmt,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context, Result};

/// Shared flag that stops a running job at the next safe point.
#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

/// The error of a job that did what "Stop" asked for.
#[derive(Debug)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("Cancelled")
    }
}

impl std::error::Error for Cancelled {}

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Call this between steps, so that "Stop" works quickly.
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(Cancelled.into());
        }
        Ok(())
    }
}

/// Gives memory back to the system that was only needed for a moment. The library of C keeps it for the next time, and
/// after the whole store was read that is most of what the program has.
pub fn give_back() {
    #[cfg(target_env = "gnu")]
    // SAFETY: it only looks at memory that nobody uses, and may run in any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Takes the middle out of a long line. What matters stands at the beginning or at the end.
pub fn shorten(line: &str, most: usize) -> Cow<'_, str> {
    if line.len() <= most {
        return line.into();
    }
    let is_whole = |at: &usize| line.is_char_boundary(*at);
    let start = (0..=most * 3 / 4).rev().find(is_whole).unwrap_or(0);
    let end = (line.len() - most / 4..line.len()).find(is_whole).unwrap_or(line.len());
    format!("{} [… {} bytes …] {}", &line[..start], end - start, &line[end..]).into()
}

/// A number for some texts. It is the same in every version of the program, so it can be written down and compared later.
#[derive(Clone, Copy)]
pub struct Fingerprint(u64);

impl Default for Fingerprint {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Fingerprint {
    /// Adds a text. Where one ends and the next one begins counts as well.
    #[must_use]
    pub fn with(self, bytes: impl AsRef<[u8]>) -> Self {
        let bytes = bytes.as_ref();
        let length = (bytes.len() as u64).to_le_bytes();
        let add = |hash: u64, byte: &u8| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        Self(length.iter().chain(bytes).fold(self.0, add))
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(formatter, "{:016x}", self.0)
    }
}

/// Writes a file so that readers see either the old or the new content, never half of it.
pub fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let parent = path.parent().context("path has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("Cannot create {}", parent.display()))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = parent.join(format!(".{name}.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&temporary);
    let write = || -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).mode(mode).open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    };
    write()
        .inspect_err(|_| {
            let _ = fs::remove_file(&temporary);
        })
        .with_context(|| format!("Cannot write {}", path.display()))
}

/// A folder for one test, which is gone after it.
#[cfg(test)]
pub struct Scratch(pub std::path::PathBuf);

#[cfg(test)]
impl Scratch {
    pub fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("nix-manager-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }
}

#[cfg(test)]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Writes a program for a test. Another process does that: whatever a test starts while this one has the file open would
/// have it open as well, and nobody can run a file that somebody is writing.
#[cfg(test)]
pub fn write_script(path: &Path, text: &str) {
    use std::process::{Command, Stdio};
    let mut shell = Command::new("sh");
    shell.args(["-c", "cat > \"$0\" && chmod 755 \"$0\""]).arg(path).stdin(Stdio::piped());
    let mut shell = shell.spawn().unwrap();
    std::io::Write::write_all(&mut shell.stdin.take().unwrap(), text.as_bytes()).unwrap();
    assert!(shell.wait().unwrap().success());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_stay_the_same() {
        let of = |texts: &[&str]| {
            texts.iter().fold(Fingerprint::default(), |sum, text| sum.with(text)).to_string()
        };
        assert_eq!(of(&[]), "cbf29ce484222325");
        // Whoever changes this makes everything look new that was written down before.
        assert_eq!(of(&["a", "bc"]), "ba1e1f0e0704d8ea");
        assert_ne!(of(&["a", "bc"]), of(&["ab", "c"]));
    }

    #[test]
    fn long_lines_lose_their_middle() {
        assert_eq!(shorten("short", 8), "short");
        assert_eq!(shorten("0123456789", 8), "012345 [… 2 bytes …] 89");
        // Letters are never cut in half.
        assert_eq!(shorten("ääääää", 8), "äää [… 4 bytes …] ä");
    }
}
