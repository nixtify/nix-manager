//! The room on the disk, and the jobs that give some of it back.

use std::{
    ffi::CString,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use super::{
    changed::Changed,
    explain::Problem,
    live::{ItemKind, ItemState, Live},
    nixlog::{self, Reader},
    run,
    store::{self, Graph},
};
use crate::util::Cancel;

/// The size of a disk and what is left of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Disk {
    pub size: u64,
    pub left: u64,
}

pub fn disk() -> Option<Disk> {
    room("/nix/store")
}

/// The room on the disk that a folder is on.
pub fn room(path: &str) -> Option<Disk> {
    let path = CString::new(path).ok()?;
    let mut data = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: The path ends with a zero, and the result is only read if the call says that it filled it in.
    let data = unsafe {
        if libc::statvfs(path.as_ptr(), data.as_mut_ptr()) != 0 {
            return None;
        }
        data.assume_init()
    };
    let block = data.f_frsize as u64;
    Some(Disk { size: data.f_blocks as u64 * block, left: data.f_bavail as u64 * block })
}

pub const LOOK_AROUND: &str = "Look around";
pub const DELETE: &str = "Delete";
pub const LINK: &str = "Link the same files";
pub const CLEAN_STEPS: [(&str, &str); 2] = [(LOOK_AROUND, "search"), (DELETE, "delete")];
pub const REMOVE: &str = "Remove";
pub const REMOVE_STEPS: [(&str, &str); 2] = [(super::prepare::PASSWORD, "lock"), (REMOVE, "delete")];
/// NixOS has this if somebody has asked for it with `nix.optimise.automatic`.
const OPTIMISE_TIMER: &str = "/etc/systemd/system/nix-optimise.timer";
pub const OPTIMISE_STEPS: [(&str, &str); 1] = [(LINK, "link")];

/// Deletes everything that nothing needs. The answer is how many bytes that gave back.
pub fn collect(expected: u64, live: &Live, cancel: &Cancel) -> Result<u64> {
    live.step(LOOK_AROUND, "Finding out what is still needed");
    let before = disk();
    // The disk itself only notices much later that something is gone.
    let store = Graph::everything().ok();
    if let Some(store) = &store {
        live.result(format!("{} parts in the store", nixlog::figure(store.len())));
        live.line("In the store", format!("{} parts", nixlog::figure(store.len())));
    }
    let mut gone = 0;
    let mut command = run::nix(&["store", "gc", "--log-format", "internal-json"]);
    run::clean(&mut command);
    let mut count = 0_u64;
    let mut reader = Reader::new(live).without_tiles();
    let mut freed = None;
    let outcome = run::follow(command, &live.log, cancel, |line| {
        if let Some((_, rest)) = line.split_once("\"msg\":\"deleting '")
            && let Some((path, _)) = rest.split_once('\'')
        {
            if count == 0 {
                live.step(DELETE, "Deleting what nothing needs");
                live.has_changed(Changed::Store);
            }
            count += 1;
            let mut live = live.lock();
            let size = store.as_ref().map_or(0, |store| store.size_of(path));
            let item = live.item(path, ItemKind::Delete);
            item.end(ItemState::Done);
            item.size = size;
            gone += size;
            live.receive(gone);
            if expected > 0 {
                live.to_receive = expected;
                live.fraction = Some((gone as f64 / expected as f64).min(0.98));
            }
        } else {
            if line.contains("determining live/dead paths") {
                live.line("Everything that is in use", "found");
                live.now("Following everything that is still needed");
            }
            freed = freed.or_else(|| freed_bytes(line));
            reader.line(line);
        }
    })?;
    if !outcome.is_ok() {
        return Err(reader.explain(&outcome, PathBuf::new()).into());
    }
    if count > 0 {
        live.result(format!("{} parts", nixlog::figure(count as usize)));
    }
    let measured = disk().zip(before).map(|(now, before)| now.left.saturating_sub(before.left));
    Ok(freed.or_else(|| freed_bytes(&outcome.stdout)).or(measured).unwrap_or_default())
}

/// "24343 store paths deleted, 12.0 GiB freed", in one form or another.
fn freed_bytes(text: &str) -> Option<u64> {
    let (before, _) = text.split_once(" freed")?;
    let mut words = before.rsplit([' ', ',']).filter(|word| !word.is_empty());
    let unit = words.next()?;
    let number: f64 = words.next()?.parse().ok()?;
    let power = match unit {
        "KiB" => 10,
        "MiB" => 20,
        "GiB" => 30,
        "TiB" => 40,
        _ => 0,
    };
    Some((number * f64::from(power).exp2()) as u64)
}

/// Replaces files with the same content by links to one of them.
pub fn optimise(live: &Live, cancel: &Cancel) -> Result<u64> {
    live.step(LINK, "Looking for files that are there twice");
    let before = disk().context("Cannot read the size of the disk")?;
    let mut command = run::nix(&["store", "optimise", "--verbose", "--log-format", "internal-json"]);
    run::clean(&mut command);
    let mut reader = Reader::new(live).without_tiles();
    let outcome = run::follow(command, &live.log, cancel, |line| {
        if let Some((done, all)) = optimised(line) {
            let mut live = live.lock();
            live.fraction = (all > 0).then(|| done as f64 / all as f64);
            live.counted = (done as usize, all as usize);
        } else if let Some(size) = nixlog::linked(line) {
            {
                let mut live = live.lock();
                let all = live.received + size;
                live.receive(all);
            }
            live.has_changed(Changed::Store);
        } else if let Some(path) =
            line.split_once("optimising path '").and_then(|(_, rest)| rest.split('\'').next())
        {
            let (name, version) = store::split_name(path);
            live.line(name, version);
        }
        reader.line(line);
    })?;
    if !outcome.is_ok() {
        return Err(reader.explain(&outcome, PathBuf::new()).into());
    }
    Ok(disk().map_or(0, |now| now.left.saturating_sub(before.left)))
}

fn optimised(line: &str) -> Option<(u64, u64)> {
    let (_, rest) = line.split_once("\"action\":\"result\",\"fields\":[")?;
    let (fields, end) = rest.split_once(']')?;
    if !end.ends_with("\"type\":105}") {
        return None;
    }
    let mut numbers = fields.split(',').map(|number| number.parse().ok());
    Some((numbers.next()??, numbers.next()??))
}

/// Deletes generations of the system, which needs admin rights.
pub fn delete(numbers: &[u32], live: &Live, cancel: &Cancel, on_ready: impl Fn()) -> Result<()> {
    if numbers.is_empty() {
        return Err(Problem::new("Nothing is selected", "Choose the generations that can go.").into());
    }
    live.step(super::prepare::PASSWORD, "Waiting for the password");
    let numbers: Vec<String> = numbers.iter().map(u32::to_string).collect();
    let mut arguments = vec!["clean"];
    arguments.extend(numbers.iter().map(String::as_str));
    let ready = || {
        live.step(REMOVE, "Removing generations");
        on_ready();
    };
    super::root::run(&arguments, live, cancel, ready, || Ok(())).map(drop)
}

/// Whether Nix takes care on its own of files that are there twice, with every build or once in a while.
pub fn optimises_itself() -> bool {
    let answer = run::read(run::nix(&["config", "show", "auto-optimise-store"]));
    answer.is_ok_and(|answer| answer.trim() == "true") || Path::new(OPTIMISE_TIMER).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_messages() {
        assert_eq!(freed_bytes("12 store paths deleted, 1.50 MiB freed"), Some(1572864));
        assert_eq!(freed_bytes("3 store paths deleted, 2.0 KiB freed (extra)"), Some(2048));
        assert_eq!(freed_bytes("nothing"), None);
        let line = r#"@nix {"action":"result","fields":[5,20,0,0],"id":1,"type":105}"#;
        assert_eq!(optimised(line), Some((5, 20)));
    }

    #[test]
    fn a_disk_has_a_size() {
        assert!(disk().is_none_or(|disk| disk.size >= disk.left));
    }
}
