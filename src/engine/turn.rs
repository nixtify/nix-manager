//! One job at a time, also if the window and the terminal are both open. Whoever works holds a file, and the system lets
//! go of it as soon as that program is gone.

use std::fs::{self, File, TryLockError};

use crate::paths;

#[derive(Debug)]
pub struct Turn {
    _file: Option<File>,
}

impl Turn {
    /// Nothing while somebody else works. If the file cannot be made, nobody knows that, and it is no reason to stop.
    pub fn take() -> Option<Self> {
        let open = || {
            fs::create_dir_all(paths::state_dir())?;
            File::create(paths::state_dir().join("turn"))
        };
        let Ok(file) = open() else { return Some(Self { _file: None }) };
        match file.try_lock() {
            Err(TryLockError::WouldBlock) => None,
            Ok(()) => Some(Self { _file: Some(file) }),
            Err(TryLockError::Error(_)) => Some(Self { _file: None }),
        }
    }
}
