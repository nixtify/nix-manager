//! The pictures that were seen before. They stay in the cache, because what has such a name never changes.

use std::{
    fs,
    path::{Path, PathBuf},
    process,
    time::SystemTime,
};

use anyhow::{Context, Result};

use super::{
    File,
    server::{HOST, config, curl, no_answer},
};
use crate::engine::{place, run};

/// How many are downloaded in one go, one after the other. The server refuses somebody who wants a lot at once.
pub const GROUP: usize = 12;
/// Bytes of one picture. The usual ones have fifty thousand.
const LARGEST: u64 = 4_000_000;
/// Bytes of all of them, and how much stays when that is too much.
const ALL: (u64, u64) = (96_000_000, 64_000_000);

fn folder() -> PathBuf {
    place::cache("pictures")
}

/// A picture that is here already.
pub fn read(file: &File) -> Option<Vec<u8>> {
    let path = folder().join(&file.0);
    fs::metadata(&path).ok().filter(|known| known.is_file() && known.len() <= LARGEST)?;
    fs::read(path).ok()
}

/// Downloads some pictures into the cache. One that the server does not have is still missing after that, and it is an
/// error if the server does not answer at all.
pub fn fetch(files: &[File]) -> Result<()> {
    let folder = folder();
    for name in super::FOLDERS {
        fs::create_dir_all(folder.join(name)).context("Cannot keep pictures")?;
    }
    // A half one never has the name of a whole one.
    let part = |file: &File| folder.join(format!("{}.{}.part", file.0, process::id()));
    let options: Vec<(String, String)> = files
        .iter()
        .map(|file| (format!("{HOST}/{}", file.0), part(file).to_string_lossy().into_owned()))
        .collect();
    let options: Vec<(&str, &str)> =
        options.iter().flat_map(|(url, path)| [("url", &**url), ("output", &**path)]).collect();
    let mut command = curl();
    command.args(["--max-time", "20", "--max-filesize", &LARGEST.to_string()]);
    command.args(["--write-out", "%{http_code} %{exitcode} %{filename_effective}\\n"]);
    let output = run::output(command, config(&options).as_bytes())?;
    let said = String::from_utf8_lossy(&output.stdout);
    for file in files {
        let part = part(file);
        let is_whole = has_arrived(&said, &part.to_string_lossy());
        if !is_whole || fs::rename(&part, folder.join(&file.0)).is_err() {
            let _ = fs::remove_file(&part);
        }
    }
    tidy(&folder, ALL);
    let codes = || said.lines().filter_map(|line| line.split(' ').next());
    let is_too_much = codes().any(|code| ["403", "429"].contains(&code));
    if is_too_much || codes().all(|code| code == "000") {
        return Err(no_answer(is_too_much).into());
    }
    Ok(())
}

fn has_arrived(said: &str, path: &str) -> bool {
    said.lines().any(|line| line.strip_prefix("200 0 ") == Some(path))
}

/// Takes the oldest away if all of them take too much room.
fn tidy(folder: &Path, (most, kept): (u64, u64)) {
    let entries = |folder: &Path| fs::read_dir(folder).into_iter().flatten().flatten();
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries(folder)
        .flat_map(|part| entries(&part.path()))
        .filter_map(|file| {
            let known = file.metadata().ok()?;
            Some((known.modified().ok()?, known.len(), file.path()))
        })
        .collect();
    let mut size: u64 = files.iter().map(|(_, size, _)| size).sum();
    if size <= most {
        return;
    }
    files.sort();
    for (_, own, path) in files {
        if size <= kept {
            break;
        }
        if fs::remove_file(path).is_ok() {
            size -= own;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::util::Scratch;

    #[test]
    fn only_whole_pictures_are_kept() {
        let said = "200 0 /c/a.svg.1.part\n404 22 /c/b.svg.1.part\n200 18 /c/d.svg.1.part\n";
        let is_here = |name: &str| has_arrived(said, &format!("/c/{name}.svg.1.part"));
        assert_eq!(["a", "b", "d", "e"].map(is_here), [true, false, false, false]);
    }

    #[test]
    fn the_oldest_make_room() {
        let scratch = Scratch::new("pictures");
        let folder = scratch.0.join("icons");
        fs::create_dir_all(&folder).unwrap();
        for (age, name) in ["new", "old", "older"].iter().enumerate() {
            let file = fs::File::create(folder.join(name)).unwrap();
            file.set_len(100).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(60 * age as u64)).unwrap();
        }
        let names = || {
            let mut names: Vec<_> =
                fs::read_dir(&folder).unwrap().map(|file| file.unwrap().file_name()).collect();
            names.sort();
            names
        };
        tidy(&scratch.0, (300, 100));
        assert_eq!(names(), ["new", "old", "older"]);
        tidy(&scratch.0, (299, 200));
        assert_eq!(names(), ["new", "old"]);
    }
}
