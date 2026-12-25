//! Reads the files in which the kernel tells about the computer. Which of them are there depends on the hardware, on
//! its driver and on the version of the kernel. A missing or broken one is normal: it is no answer, never an error.

use std::{
    borrow::Cow,
    env,
    fmt::{self, Write},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    str::FromStr,
};

/// The folder that has `proc`, `sys` and `run` in it. Tests put whole computers into folders of their own.
#[derive(Clone, Debug)]
pub struct Tree(PathBuf);

impl Default for Tree {
    fn default() -> Self {
        // For looking at the window of a computer that is not here.
        let made_up = env::var_os("NIX_MANAGER_COMPUTER").filter(|_| cfg!(debug_assertions));
        Self(made_up.map_or_else(|| "/".into(), PathBuf::from))
    }
}

impl Tree {
    /// `path` has no slash at the start, as in "proc/stat".
    pub fn at(&self, path: impl AsRef<Path>) -> PathBuf {
        self.0.join(path)
    }

    pub fn text(&self, path: impl AsRef<Path>) -> String {
        text(self.at(path))
    }
}

/// Everything in a file, and nothing if it cannot be read.
pub fn text(path: impl AsRef<Path>) -> String {
    // Names in there can have any bytes in them.
    fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default()
}

/// What is in a file that has only one thing to say.
pub fn word(path: impl AsRef<Path>) -> Option<String> {
    short(path, |word| Some(word.to_string()))
}

pub fn number<T: FromStr>(path: impl AsRef<Path>) -> Option<T> {
    short(path, |word| word.parse().ok())
}

/// The kernel gives such an answer in one piece. To ask for its size first, and then whether there is more, takes as
/// long as the answer itself, and that adds up with a hundred files in a second.
fn short<T>(path: impl AsRef<Path>, understand: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    let mut bytes = [0; 1024];
    let length = File::open(path).ok()?.read(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes[..length]);
    Some(text.trim()).filter(|word| !word.is_empty()).and_then(understand)
}

/// Sensors count in thousandths of a degree.
pub fn degrees(path: impl AsRef<Path>) -> Option<f64> {
    let degrees = number::<f64>(path)? / 1000.0;
    // Those that are asleep say zero or nonsense.
    (1.0..150.0).contains(&degrees).then_some(degrees)
}

/// What is in a folder, in the order of the names.
pub fn folder(path: impl AsRef<Path>) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> =
        fs::read_dir(path).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    all.sort();
    all
}

pub fn file_name(path: &Path) -> &str {
    path.file_name().and_then(|name| name.to_str()).unwrap_or_default()
}

/// The folder of every sensor whose driver has one of these names.
pub fn sensors(tree: &Tree, drivers: &[&str]) -> Vec<PathBuf> {
    let is_wanted =
        |folder: &PathBuf| word(folder.join("name")).is_some_and(|name| drivers.contains(&&*name));
    folder(tree.at("sys/class/hwmon")).into_iter().filter(is_wanted).collect()
}

/// "0-2,8" → 0, 1, 2, 8
pub fn list(text: &str) -> Vec<usize> {
    let range = |part: &str| {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        Some(first.trim().parse().ok()?..=last.trim().parse().ok()?)
    };
    text.split(',').filter_map(range).flatten().collect()
}

/// The value behind a name, in files with a line for each.
pub fn field<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':')).map(str::trim)
}

/// Reads hundreds of small files one after the other, without new memory for each.
pub struct Reader {
    tree: Tree,
    path: String,
    bytes: Vec<u8>,
}

impl Reader {
    /// Longer command lines are cut off, and everything else is shorter.
    const ROOM: usize = 8192;

    pub fn new(tree: Tree) -> Self {
        Self { tree, path: String::new(), bytes: vec![0; Self::ROOM] }
    }

    /// Reads only once, as above.
    pub fn read(&mut self, path: fmt::Arguments) -> Option<Cow<'_, str>> {
        self.path.clear();
        self.path.write_fmt(path).ok()?;
        let length = File::open(self.tree.at(&self.path)).ok()?.read(&mut self.bytes).ok()?;
        Some(String::from_utf8_lossy(&self.bytes[..length]))
    }
}

#[cfg(test)]
pub mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// A computer that a test has made up. It is gone when the test is over.
    pub struct Computer(pub Tree);

    impl Computer {
        pub fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("nix-manager-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(Tree(folder))
        }

        pub fn write(&self, path: impl AsRef<Path>, text: impl AsRef<[u8]>) {
            let path = self.0.at(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        pub fn write_all(&self, folder: &str, files: &[(&str, &str)]) {
            files.iter().for_each(|(name, text)| self.write(format!("{folder}/{name}"), text));
        }

        /// The target is only text, as in `/proc/<pid>/exe`. Within the computer it has to be relative.
        pub fn link(&self, path: &str, target: &str) {
            let path = self.0.at(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let _ = fs::remove_file(&path);
            symlink(target, path).unwrap();
        }

        pub fn remove(&self, path: &str) {
            let path = self.0.at(path);
            if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }.unwrap();
        }
    }

    impl Drop for Computer {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.at(""));
        }
    }

    #[test]
    fn broken_files_are_no_answer() {
        let computer = Computer::new("kernel");
        computer.write("sys/hot", "61500\n");
        computer.write("sys/asleep", "0\n");
        computer.write("sys/broken", "\u{0}what\n");
        computer.write("proc/name", b"caf\xe9\n");
        let at = |name: &str| computer.0.at(name);
        assert_eq!(degrees(at("sys/hot")), Some(61.5));
        assert_eq!((degrees(at("sys/asleep")), degrees(at("sys/broken"))), (None, None));
        assert_eq!((number::<u64>(at("sys/missing")), word(at("sys/missing"))), (None, None));
        assert_eq!(word(at("proc/name")).as_deref(), Some("caf\u{fffd}"));
        let mut reader = Reader::new(computer.0.clone());
        assert_eq!(reader.read(format_args!("sys/{}", "hot")).as_deref(), Some("61500\n"));
        assert_eq!(reader.read(format_args!("sys")), None);
    }

    #[test]
    fn lists_of_numbers() {
        assert_eq!(list("0-2,8\n"), [0, 1, 2, 8]);
        assert_eq!(list("5"), [5]);
        assert!(list("\n").is_empty() && list("x-y").is_empty());
    }
}
