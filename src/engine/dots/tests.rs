//! Two computers and a server in a temporary folder.

use std::{
    ffi::{OsStr, OsString},
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use super::*;
use crate::{
    engine::{changed::Changed, history::Task},
    util::Scratch,
};

const START: [(&str, &str); 3] =
    [("config/a/x", "1\n2\n3\n4\n5\n6\n7\n"), ("config/b/y", "old\n"), ("other.nix", "x\n")];

struct Lab {
    desk: Dots,
    laptop: Dots,
    server: PathBuf,
    _folder: Scratch,
}

impl Lab {
    /// Both computers have the same files, which the server knows.
    fn new(name: &str) -> Self {
        let folder = Scratch::new(&format!("dots-{name}"));
        let start = fs::canonicalize(&folder.0).unwrap();
        let server = start.join("server.git");
        git(&start, &["init", "--quiet", "--bare", "--initial-branch=main", "server.git"]);
        let desk = computer(&start, "desk");
        for (path, text) in START {
            desk.put(path, text);
        }
        git(&desk.repo.folder, &["add", "."]);
        git(&desk.repo.folder, &["commit", "--quiet", "-m", "Start"]);
        git(&desk.repo.folder, &["push", "--quiet", "origin", "main"]);
        let laptop = computer(&start, "laptop");
        Self { desk, laptop, server, _folder: folder }
    }

    /// The titles of all commits on the server, the newest first.
    fn sent(&self) -> Vec<String> {
        let titles = git(&self.server, &["log", "--format=%s", "main"]);
        titles.lines().map(|title| title.split(" 20").next().unwrap().to_string()).collect()
    }

    /// A file as the server has it.
    fn on_server(&self, path: &str) -> String {
        git(&self.server, &["show", &format!("main:{path}")])
    }
}

/// A computer with a clone of the server. The program only knows how to switch the automatic sync.
fn computer(start: &Path, name: &str) -> Dots {
    let place = start.join(name);
    fs::create_dir_all(place.join("home")).unwrap();
    git(start, &["clone", "--quiet", "server.git", &format!("{name}/repo")]);
    let program = place.join("dots");
    let script =
        "#!/bin/sh\ncd \"$(dirname \"$0\")\"\ncase \"$1\" in\non) touch switch;;\noff) rm switch;;\nesac\n";
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let mut repo = Repo::at(place.join("repo"));
    repo.side = place.join("side");
    let dots = Dots {
        repo,
        apps: vec!["a".into(), "b".into()],
        computer: name.into(),
        config: place.join("home"),
        switch: place.join("switch"),
        copies: place.join("copies"),
        program: program.into(),
    };
    for (key, value) in [("user.name", name), ("user.email", "t@example.org"), ("commit.gpgSign", "false")] {
        git(&dots.repo.folder, &["config", key, value]);
    }
    dots
}

fn git(folder: &Path, arguments: &[&str]) -> String {
    let mut command = run::git(folder, &["-c", "user.name=T", "-c", "user.email=t@example.org"]);
    command.args(["-c", "commit.gpgSign=false"]).args(arguments);
    run::read(command).unwrap_or_else(|error| panic!("{arguments:?}: {error}"))
}

/// A script that does something in the middle of what Git does.
fn script(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{text}")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn exchange(direction: Direction) -> Exchange {
    Exchange { direction, ..Exchange::default() }
}

impl Dots {
    fn put(&self, path: &str, text: &str) {
        let path = self.repo.folder.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn get(&self, path: &str) -> String {
        fs::read_to_string(self.repo.folder.join(path)).unwrap()
    }

    fn commit(&self, title: &str) {
        git(&self.repo.folder, &["commit", "--quiet", "--all", "-m", title]);
    }

    fn status(&self) -> String {
        git(&self.repo.folder, &["status", "--porcelain"])
    }

    fn exchange(&self, exchange: Exchange) -> Result<Done> {
        self.obey(Order::Sync(exchange))
    }

    /// Somebody looks at the page and chooses.
    fn choose(&self, winners: Vec<(OsString, Winner)>) -> Exchange {
        Exchange { winners, seen: self.state().traffic.there, ..exchange(Direction::Both) }
    }

    fn sync(&self, direction: Direction) -> Done {
        self.exchange(exchange(direction))
            .unwrap_or_else(|error| panic!("{error}: {}", Problem::of(&error).excerpt))
    }

    fn refusal(&self, direction: Direction) -> Problem {
        let problem = Problem::of(&self.exchange(exchange(direction)).unwrap_err());
        assert!(!problem.reason.is_empty() && !problem.advice.is_empty(), "{problem:?}");
        problem
    }

    fn obey(&self, order: Order) -> Result<Done> {
        self.watch(order).0
    }

    /// The same, with what the order says about changes.
    fn watch(&self, order: Order) -> (Result<Done>, Changed) {
        let live = Live::new(order.steps());
        let done = order.run(self, &live, &Cancel::default());
        let changed = live.lock().changed;
        (done, changed)
    }

    /// Takes something out of Git and keeps it here, as somebody does at a terminal.
    fn let_go(&self, path: &str) {
        git(&self.repo.folder, &["rm", "-r", "--quiet", "--cached", path]);
        self.ignore(path);
    }

    /// Only on this computer, as with the list of Git for everything.
    fn ignore(&self, path: &str) {
        let list = self.repo.folder.join(".git/info/exclude");
        let known = fs::read_to_string(&list).unwrap_or_default();
        fs::write(list, format!("{known}/{path}\n")).unwrap();
    }

    fn folder(&self, name: &str) -> Folder {
        self.state()
            .folders
            .into_iter()
            .find(|folder| folder.name == name)
            .unwrap_or_else(|| panic!("no {name}"))
    }
}

fn paths(changes: &[Change]) -> Vec<&str> {
    changes.iter().map(|change| change.path.to_str().unwrap()).collect()
}

// What is known

#[test]
fn every_folder_has_its_place() {
    let lab = Lab::new("folders");
    let (dots, home) = (&lab.desk, &lab.desk.config);
    for name in ["c", "d", "f", "g"] {
        dots.put(&format!("config/{name}/file"), "x");
    }
    dots.obey(Order::Link { name: "a".into() }).unwrap();
    symlink(dots.shared().join("gone"), home.join("gone")).unwrap();
    symlink("/nowhere", home.join("c")).unwrap();
    symlink(home.join("own"), home.join("d")).unwrap();
    symlink("../repo/config/f", home.join("f")).unwrap();
    symlink("/dev/null", home.join("file link")).unwrap();
    fs::write(home.join("file"), "x").unwrap();
    fs::write(home.join("g"), "a file in the way").unwrap();
    for name in ["b", "own", "two words\nand a line", "Üb"] {
        fs::create_dir(home.join(name)).unwrap();
        fs::write(home.join(name).join("file"), "1234").unwrap();
    }
    // `dots` makes this one for something in its list that nobody has yet.
    fs::create_dir(dots.shared().join("own")).unwrap();
    lab.laptop.put("config/new/x", "x");
    lab.laptop.sync(Direction::Send);
    dots.ask().unwrap();

    let state = dots.state();
    assert_eq!(state.problem, None);
    let standings: Vec<(&str, &Standing)> =
        state.folders.iter().map(|folder| (folder.name.to_str().unwrap(), &folder.standing)).collect();
    let elsewhere = |to: PathBuf, is_broken| Standing::Elsewhere { to, is_broken, is_in_repository: true };
    assert_eq!(
        standings,
        [
            ("a", &Standing::Linked),
            ("b", &Standing::Double),
            ("c", &elsewhere("/nowhere".into(), true)),
            ("d", &elsewhere(home.join("own"), false)),
            ("f", &Standing::Linked),
            ("g", &Standing::Double),
            ("gone", &Standing::Gone),
            ("new", &Standing::Coming),
            ("own", &Standing::Here),
            ("two words\nand a line", &Standing::Here),
            ("Üb", &Standing::Here),
        ]
    );
    let own = dots.folder("own");
    assert_eq!((own.size, own.is_managed), (folders::Size { bytes: 4, files: 1, is_all: true }, false));
    assert!(own.changed.is_some_and(|time| time > 1_700_000_000));
    assert!(dots.folder("a").is_managed && state.asked.is_some() && !state.is_automatic);
    assert_eq!((dots.folder("new").waiting, dots.folder("c").unsent), (1, 1));
}

#[test]
fn folders_that_are_better_left_out() {
    let lab = Lab::new("cautions");
    let home = &lab.desk.config;
    let put = |path: &str, text: &str| {
        fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
        fs::write(home.join(path), text).unwrap();
    };
    put("mail/config.toml", "name = \"x\"\npassword = \"two words\"\n");
    put("mail/deep/Cache/0", "x");
    put("discord/settings.json", "{}");
    put("nvim/.git/config", "");
    put("nvim/init.lua", "local password = nil");
    put("tool/state.db", "x");
    put("tool/id_ed25519.pub", "x");
    put("tool/keys/server.PEM", "x");
    fs::File::create(home.join("tool/big.bin")).unwrap().set_len(MOST_BYTES + 1).unwrap();
    put("clean/config", "# where the token = is\ntoken_color = \"red\"\n");
    symlink("/nix/store/abc-x/config", home.join("clean/link")).unwrap();

    let names = |name: &str| lab.desk.folder(name).cautions;
    let all = |name: &str| lab.desk.inspect(OsStr::new(name), &Cancel::default());
    assert_eq!(names("mail"), [Caution::Cache("deep/Cache".into())]);
    assert_eq!(all("mail"), [Caution::Secret("config.toml".into(), 2), Caution::Cache("deep/Cache".into())]);
    assert_eq!(all("discord"), [Caution::KeepsLogins]);
    assert_eq!(all("nvim"), [Caution::OwnRepository("".into())]);
    assert_eq!(
        all("tool"),
        [
            Caution::Login("keys/server.PEM".into()),
            Caution::Database("state.db".into()),
            Caution::TooLarge("big.bin".into())
        ]
    );
    assert_eq!(all("clean"), [Caution::FromNix("link".into())]);
    assert!(all("tool").iter().all(|caution| !caution.text().is_empty()));
}

#[test]
fn what_is_in_a_folder_and_who_has_changed_it() {
    let lab = Lab::new("files");
    lab.laptop.put("config/a/deep/z", "new\n");
    lab.laptop.sync(Direction::Both);
    lab.desk.sync(Direction::Both);
    fs::create_dir_all(lab.desk.config.join("own/.git")).unwrap();
    fs::write(lab.desk.config.join("own/.git/HEAD"), "x").unwrap();
    fs::write(lab.desk.config.join("own/file"), "12345").unwrap();
    symlink(lab.desk.shared().join("a"), lab.desk.config.join("a")).unwrap();

    let files = |name: &str| {
        let files = lab.desk.files(&lab.desk.folder(name));
        assert!(files.is_all);
        let about = |file: File| {
            let by = file.by.map(|commit| commit.computer().unwrap_or("nobody").to_string());
            (file.path.to_str().unwrap().to_string(), file.bytes, by)
        };
        files.list.into_iter().map(about).collect::<Vec<_>>()
    };
    let by = |name: &str| Some(name.to_string());
    assert_eq!(files("a"), [("deep/z".into(), 4, by("laptop")), ("x".into(), 14, by("nobody"))]);
    assert_eq!(files("b"), [("y".into(), 4, by("nobody"))]);
    assert_eq!(files("own"), [("file".into(), 5, None)]);
}

#[test]
fn a_very_large_folder_does_not_hold_anything_up() {
    let lab = Lab::new("huge");
    for number in 0..80 {
        let folder = lab.desk.config.join(format!("browser/{number}"));
        fs::create_dir_all(&folder).unwrap();
        for number in 0..100 {
            fs::write(folder.join(number.to_string()), "").unwrap();
        }
    }
    let large = lab.desk.config.join("large");
    fs::create_dir(&large).unwrap();
    fs::File::create(large.join("disk.img")).unwrap().set_len(3 << 30).unwrap();
    // One that Git does not know, and one that has grown.
    for path in ["a/disk.img", "b/y"] {
        fs::File::create(lab.desk.shared().join(path)).unwrap().set_len(3 << 30).unwrap();
    }
    let start = Instant::now();
    let state = lab.desk.state();
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    let folder = |name: &str| state.folders.iter().find(|folder| folder.name == name).unwrap();
    assert!(!folder("browser").size.is_all && folder("browser").cautions.contains(&Caution::Endless));
    assert_eq!(folder("large").size.bytes, 3 << 30);
    for (disk, before) in state.traffic.unsent.iter().zip([0, 4]) {
        assert_eq!((disk.lines, disk.sizes, disk.is_too_large), (None, (before, 3 << 30), true));
        assert_eq!(lab.desk.lines(disk).unwrap(), None);
    }
}

#[test]
fn a_repository_inside_is_never_sent() {
    let lab = Lab::new("inside");
    let desk = &lab.desk;
    let make = |name: &str| {
        let inside = desk.shared().join(name);
        fs::create_dir_all(&inside).unwrap();
        git(&inside, &["init", "--quiet"]);
        git(&inside, &["commit", "--quiet", "--allow-empty", "-m", "Inside"]);
        fs::write(inside.join("file"), "x").unwrap();
        inside
    };
    // `dots` has sent one already, of which the others only see an empty folder.
    let known = make("known");
    git(&desk.repo.folder, &["-c", "advice.addEmbeddedRepo=false", "add", "config/known"]);
    desk.commit("dots: desk");
    git(&desk.repo.folder, &["push", "--quiet", "origin", "main"]);
    git(&known, &["commit", "--quiet", "--allow-empty", "-m", "More"]);
    make("new");
    desk.put("config/a/x", "mine\n");
    assert_eq!(paths(&desk.state().traffic.unsent), ["a/x"]);
    assert_eq!(desk.sync(Direction::Both).text, "Sent 1 change");
    for name in ["known", "new"] {
        desk.obey(Order::Link { name: name.into() }).unwrap();
        assert_eq!(desk.folder(name).cautions, [Caution::OwnRepository("".into())]);
    }
}

#[test]
fn changes_on_both_sides_line_by_line() {
    let lab = Lab::new("changes");
    lab.laptop.put("config/b/y", "new\nand more\n");
    lab.laptop.sync(Direction::Send);
    let desk = &lab.desk;
    desk.put("config/a/x", "1\n2\nthree\n4\n5\n6\n7\n");
    desk.put("config/a/two words\nand a line", "a\n\nb\n");
    fs::write(desk.shared().join("a/picture"), b"GIF\0\xff").unwrap();
    desk.put("other.nix", "mine\n");
    desk.ask().unwrap();

    let state = desk.state();
    let (unsent, waiting) = (&state.traffic.unsent, &state.traffic.waiting);
    assert_eq!(paths(unsent), ["a/picture", "a/two words\nand a line", "a/x"]);
    assert_eq!(
        unsent.iter().map(|change| change.lines).collect::<Vec<_>>(),
        [None, Some((3, 0)), Some((1, 1))]
    );
    assert_eq!((unsent[0].kind(), unsent[2].kind()), (Kind::Added, Kind::Changed));
    assert_eq!((unsent[0].sizes, unsent[2].sizes), ((0, 5), (14, 18)));
    let pieces = desk.lines(&unsent[2]).unwrap().unwrap();
    let line = |side, text: &str| (side, text.to_string());
    assert_eq!((pieces.len(), pieces[0].starts), (1, (1, 1)));
    assert_eq!(
        pieces[0].lines[2..5],
        [line(Side::Removed, "3"), line(Side::Added, "three"), line(Side::Both, "4")]
    );
    let pieces = desk.lines(&unsent[1]).unwrap().unwrap();
    assert_eq!(pieces[0].lines, [line(Side::Added, "a"), line(Side::Added, ""), line(Side::Added, "b")]);

    assert_eq!(paths(waiting), ["b/y"]);
    assert_eq!(waiting[0].by.as_ref().unwrap().computer(), Some("laptop"));
    assert!(waiting[0].time.unwrap() > 1_700_000_000);
    let pieces = desk.lines(&waiting[0]).unwrap().unwrap();
    assert_eq!(
        pieces[0].lines,
        [line(Side::Removed, "old"), line(Side::Added, "new"), line(Side::Added, "and more")]
    );
    assert_eq!((state.traffic.others, state.traffic.conflicts.len(), state.problem), (1, 0, None));
    assert_eq!((desk.folder("a").unsent, desk.folder("b").waiting), (3, 1));
}

// Getting and sending

#[test]
fn both_sides_come_together_and_nothing_else_is_touched() {
    let lab = Lab::new("sync");
    let (desk, laptop) = (&lab.desk, &lab.laptop);
    laptop.put("config/b/y", "new\n");
    laptop.put("config/b/two words\nand a line", "x");
    assert_eq!(laptop.sync(Direction::Both).text, "Sent 2 changes");
    // Something staged, something changed after that, and a file that Git does not know.
    desk.put("other.nix", "staged\n");
    git(&desk.repo.folder, &["add", "other.nix"]);
    desk.put("other.nix", "staged and changed\n");
    desk.put("notes", "mine\n");
    let before = desk.status();
    desk.put("config/a/x", "mine\n");
    fs::remove_file(desk.shared().join("b/y")).unwrap();
    desk.put("config/b/y", "old\n");

    assert_eq!(desk.sync(Direction::Both).text, "Got 2 changes and sent 1");
    assert_eq!((desk.get("config/b/y"), lab.on_server("config/a/x")), ("new\n".into(), "mine\n".into()));
    assert_eq!((desk.status(), desk.get("other.nix")), (before, "staged and changed\n".into()));
    assert_eq!(git(&desk.repo.folder, &["show", ":other.nix"]), "staged\n");
    assert_eq!(git(&desk.repo.folder, &["stash", "list"]), "");
    // Without a common file, there is no need for a merge.
    assert_eq!(lab.sent(), ["dots: desk", "dots: laptop", "Start"]);
    assert_eq!(desk.sync(Direction::Both).text, "Everything is the same already");
    assert_eq!(laptop.sync(Direction::Get).text, "Got 1 change");
    assert_eq!(laptop.get("config/a/x"), "mine\n");
}

#[test]
fn different_lines_of_one_file_fit_together() {
    let lab = Lab::new("merge");
    lab.laptop.put("config/a/x", "one\n2\n3\n4\n5\n6\n7\n");
    lab.laptop.sync(Direction::Send);
    lab.desk.put("config/a/x", "1\n2\n3\n4\n5\n6\nseven\n");
    lab.desk.ask().unwrap();
    assert!(lab.desk.state().traffic.conflicts.is_empty());
    assert_eq!(lab.desk.sync(Direction::Get).text, "Got 1 change");
    assert_eq!(lab.desk.get("config/a/x"), "one\n2\n3\n4\n5\n6\nseven\n");
    assert_eq!(lab.sent(), ["dots: laptop", "Start"]);
    assert_eq!(paths(&lab.desk.state().traffic.unsent), ["a/x"]);
    assert_eq!(lab.desk.sync(Direction::Both).text, "Sent 1 change");
    assert_eq!(lab.on_server("config/a/x"), "one\n2\n3\n4\n5\n6\nseven\n");
    // What came out of it is a version of its own, and can be taken back.
    lab.desk.put("config/a/x", "worse\n");
    lab.desk.sync(Direction::Both);
    let versions = lab.desk.versions(Path::new("a/x")).unwrap();
    assert_eq!(versions.len(), 5);
    lab.desk.obey(Order::TakeBack { path: "a/x".into(), commit: versions[1].id.clone() }).unwrap();
    assert_eq!(lab.desk.get("config/a/x"), "one\n2\n3\n4\n5\n6\nseven\n");
}

#[test]
fn sending_changes_no_file_here() {
    let lab = Lab::new("send");
    lab.laptop.put("config/b/y", "new\n");
    lab.laptop.sync(Direction::Send);
    lab.desk.put("config/a/x", "mine\n");
    // With `dots push`, this fails because the other computer is ahead.
    assert_eq!(lab.desk.sync(Direction::Send).text, "Sent 1 change");
    assert_eq!(lab.desk.get("config/b/y"), "old\n");
    assert_eq!((lab.on_server("config/a/x"), lab.on_server("config/b/y")), ("mine\n".into(), "new\n".into()));
    let state = lab.desk.state();
    assert_eq!((state.traffic.unsent.len(), paths(&state.traffic.waiting)), (0, vec!["b/y"]));
    assert_eq!(lab.desk.sync(Direction::Get).text, "Got 1 change");
    assert_eq!(lab.desk.get("config/b/y"), "new\n");
    assert_eq!(lab.desk.sync(Direction::Send).text, "There is nothing to send");
}

#[test]
fn commits_of_others_are_only_sent_after_a_yes() {
    let lab = Lab::new("foreign");
    lab.desk.put("other.nix", "not finished\n");
    lab.desk.commit("Not finished");
    lab.desk.put("config/a/x", "mine\n");
    let state = lab.desk.state();
    let foreign: Vec<String> = state.traffic.foreign().map(|entry| entry.commit.id.clone()).collect();
    assert_eq!((foreign.len(), state.traffic.outgoing.len()), (1, 1));
    let before = git(&lab.desk.repo.folder, &["log", "--format=%H"]);
    for direction in [Direction::Send, Direction::Both] {
        let problem = lab.desk.refusal(direction);
        assert!(problem.title.contains("do not belong to the dots") && problem.excerpt == "Not finished");
    }
    assert_eq!(
        (lab.sent(), git(&lab.desk.repo.folder, &["log", "--format=%H"])),
        (vec!["Start".into()], before)
    );
    // Getting something is always possible.
    assert_eq!(lab.desk.sync(Direction::Get).text, "There is nothing new");
    lab.desk.exchange(Exchange { agreed: foreign, ..exchange(Direction::Both) }).unwrap();
    assert_eq!(lab.sent(), ["dots: desk", "Not finished", "Start"]);
}

#[test]
fn what_somebody_has_changed_in_a_merge_needs_a_yes_too() {
    let lab = Lab::new("merges");
    let (desk, repo) = (&lab.desk, &lab.desk.repo.folder);
    lab.laptop.put("config/b/y", "new\n");
    lab.laptop.sync(Direction::Send);
    desk.put("config/a/x", "mine\n");
    desk.commit("dots: desk now");
    desk.ask().unwrap();
    let foreign = || {
        let state = desk.state();
        let about =
            |entry: &Entry| (entry.commit.title.clone(), entry.foreign_files().cloned().collect::<Vec<_>>());
        state.traffic.foreign().map(about).collect::<Vec<_>>()
    };
    let other = || vec![PathBuf::from("other.nix")];
    // Nothing is new in a merge that Git could do alone.
    git(repo, &["merge", "--quiet", "--no-edit", "origin/main"]);
    assert_eq!(foreign(), []);
    git(repo, &["reset", "--quiet", "--hard", "HEAD^"]);
    git(repo, &["merge", "--quiet", "--no-commit", "origin/main"]);
    desk.put("other.nix", "a private line\n");
    desk.commit("With two sides");
    assert_eq!(foreign(), [("With two sides".into(), other())]);
    // With more sides, Git does not say what it would have done.
    for name in ["one", "two"] {
        git(repo, &["switch", "--quiet", "--create", name, "origin/main"]);
        desk.put(&format!("config/a/{name}"), "x");
        git(repo, &["add", "config"]);
        desk.commit(name);
    }
    git(repo, &["switch", "--quiet", "main"]);
    git(repo, &["reset", "--quiet", "--hard", "origin/main"]);
    desk.put("config/a/x", "mine\n");
    desk.commit("dots: desk now");
    git(repo, &["merge", "--quiet", "--no-commit", "one", "two"]);
    desk.put("other.nix", "a private line\n");
    desk.commit("With three sides");
    assert_eq!(foreign(), [("With three sides".into(), other())]);
    assert_eq!(desk.refusal(Direction::Send).excerpt, "With three sides");
    assert_eq!(lab.sent(), ["dots: laptop", "Start"]);
}

#[test]
fn a_commit_that_comes_after_the_question_has_to_wait() {
    let lab = Lab::new("late");
    let desk = &lab.desk;
    // Somebody makes it while the dots are on their way.
    let late =
        "rm \"$0\"\nunset GIT_DIR GIT_INDEX_FILE\necho late >other.nix\ngit commit --quiet --all -m Late\n";
    script(&desk.repo.folder.join(".git/hooks/post-commit"), late);
    desk.put("config/a/x", "mine\n");
    let error = desk.exchange(exchange(Direction::Both)).unwrap_err();
    assert_eq!((Need::of(&error), &*Problem::of(&error).excerpt), (Some(Need::Answer), "Late"));
    assert_eq!(lab.sent(), ["Start"]);
    let agreed = desk.state().traffic.foreign().map(|entry| entry.commit.id.clone()).collect();
    desk.exchange(Exchange { agreed, ..exchange(Direction::Both) }).unwrap();
    assert_eq!(lab.sent(), ["Late", "dots: desk", "Start"]);
}

#[test]
fn one_yes_is_enough_whoever_is_faster() {
    let lab = Lab::new("one-yes");
    let (desk, laptop) = (&lab.desk, &lab.laptop);
    let lines = |first: &str, last: &str| format!("{first}\n2\n3\n4\n5\n6\n{last}\n");
    laptop.put("other.nix", &lines("1", "7"));
    laptop.commit("Lines");
    git(&laptop.repo.folder, &["push", "--quiet", "origin", "main"]);
    desk.sync(Direction::Get);
    desk.put("other.nix", &lines("mine", "7"));
    desk.commit("Mine");
    let agreed: Vec<String> = desk.state().traffic.foreign().map(|entry| entry.commit.id.clone()).collect();
    desk.put("config/a/x", "mine\n");
    // The other computer is faster twice, and has changed another line of the same file. What Git makes of both is in a
    // commit that nobody was asked about, but there is nothing new in it.
    let once = lab.server.with_file_name("once");
    let faster = format!(
        "test -e '{0}' && rm \"$0\"\ntouch '{0}'\ncd '{1}' && unset GIT_DIR && sed -i '$s/$/7/' other.nix\n\
         git commit --quiet --all -m Theirs && git push --quiet origin main\n",
        once.display(),
        laptop.repo.folder.display()
    );
    script(&desk.repo.folder.join(".git/hooks/pre-push"), &faster);
    desk.exchange(Exchange { agreed, ..exchange(Direction::Both) }).unwrap();
    assert_eq!(lab.on_server("other.nix"), lines("mine", "777"));
    assert_eq!(lab.on_server("config/a/x"), "mine\n");
}

#[test]
fn tags_stay_here() {
    let lab = Lab::new("tags");
    let repo = &lab.desk.repo.folder;
    git(repo, &["config", "push.followTags", "true"]);
    git(repo, &["tag", "--annotate", "private", "-m", "A private note"]);
    lab.desk.put("config/a/x", "mine\n");
    assert_eq!(lab.desk.sync(Direction::Send).text, "Sent 1 change");
    assert_eq!(git(&lab.server, &["tag"]), "");
}

#[test]
fn there_is_no_commit_without_a_change() {
    let lab = Lab::new("empty");
    let (desk, repo) = (&lab.desk, &lab.desk.repo.folder);
    let same = |lab: &Lab| {
        assert_eq!(lab.desk.sync(Direction::Both).text, "Everything is the same already");
        assert_eq!((lab.desk.status().as_str(), lab.desk.state().traffic.unsent.len()), ("", 0));
    };
    // Staged and changed back.
    desk.put("config/a/x", "try\n");
    git(repo, &["add", "config/a/x"]);
    desk.put("config/a/x", START[0].1);
    same(&lab);
    // Out of Git, but not ignored, so it is still shared.
    git(repo, &["rm", "--quiet", "--cached", "config/a/x"]);
    assert!(desk.state().traffic.unsent.is_empty());
    same(&lab);
    assert_eq!(lab.sent(), ["Start"]);
    // Another program has locked the list of Git right after the commit.
    script(
        &repo.join(".git/hooks/post-commit"),
        "rm \"$0\"\ntouch \"$(git rev-parse --git-common-dir)/index.lock\"\n",
    );
    desk.put("config/a/x", "mine\n");
    assert_eq!(desk.refusal(Direction::Both).title, "Something else is working with the repository");
    fs::remove_file(repo.join(".git/index.lock")).unwrap();
    assert_eq!(desk.sync(Direction::Both).text, "Sent 1 change");
    same(&lab);
    assert_eq!(lab.sent(), ["dots: desk", "Start"]);
}

#[test]
fn what_is_taken_out_of_git_is_not_sent_again() {
    let lab = Lab::new("let-go");
    let (desk, laptop) = (&lab.desk, &lab.laptop);
    desk.put("config/a/token", "first\n");
    desk.sync(Direction::Both);
    laptop.sync(Direction::Get);
    desk.let_go("config/a/token");
    // Its size does not matter, because nothing of it is sent.
    fs::File::create(desk.shared().join("a/token")).unwrap().set_len(MOST_BYTES + 1).unwrap();
    let unsent = desk.state().traffic.unsent;
    assert_eq!((paths(&unsent), unsent[0].kind(), unsent[0].is_kept), (vec!["a/token"], Kind::Removed, true));
    assert_eq!(desk.sync(Direction::Both).text, "Sent 1 change");
    let files = |place: &Path| git(place, &["ls-tree", "-r", "--name-only", "main"]);
    assert_eq!(files(&lab.server), "config/a/x\nconfig/b/y\nother.nix\n");
    assert_eq!(fs::metadata(desk.shared().join("a/token")).unwrap().len(), MOST_BYTES + 1);
    assert_eq!((desk.status(), desk.state().traffic.unsent.len()), (String::new(), 0));
    desk.obey(Order::Link { name: "a".into() }).unwrap();
    let list = desk.files(&desk.folder("a")).list;
    let about = |file: &File| (file.path.display().to_string(), file.is_ignored, file.by.is_some());
    assert_eq!(
        list.iter().map(about).collect::<Vec<_>>(),
        [("token".into(), true, false), ("x".into(), false, true)]
    );
    assert_eq!(desk.sync(Direction::Both).text, "Everything is the same already");
    assert_eq!(laptop.sync(Direction::Get).text, "Got 1 change");
    assert!(!laptop.shared().join("a/token").exists());
}

#[test]
fn a_folder_that_git_ignores_belongs_to_one_computer() {
    let lab = Lab::new("let-go-folder");
    let (desk, laptop) = (&lab.desk, &lab.laptop);
    for dots in [desk, laptop] {
        dots.obey(Order::Link { name: "a".into() }).unwrap();
    }
    assert!(!desk.folder("a").is_ignored);
    desk.let_go("config/a");
    desk.put("config/a/new", "nobody gets it\n");
    let folder = desk.folder("a");
    assert_eq!((folder.standing, folder.is_ignored, folder.unsent), (Standing::Linked, true, 1));
    assert_eq!(desk.sync(Direction::Both).text, "Sent 1 change");
    assert_eq!(git(&lab.server, &["ls-tree", "-r", "--name-only", "main"]), "config/b/y\nother.nix\n");
    assert_eq!((desk.get("config/a/x"), desk.folder("a").unsent), (START[0].1.into(), 0));
    assert!(desk.files(&desk.folder("a")).list.iter().all(|file| file.is_ignored));
    laptop.sync(Direction::Get);
    assert_eq!(laptop.folder("a").standing, Standing::Gone);
    // Nobody else has it, so it can leave the repository, and everything in it stays.
    desk.obey(Order::Release { name: "a".into() }).unwrap();
    assert!(!desk.shared().join("a").exists());
    assert_eq!(fs::read_to_string(desk.config.join("a/new")).unwrap(), "nobody gets it\n");
}

#[test]
fn large_files_stay_here_whatever_else_has_changed() {
    let lab = Lab::new("large");
    let desk = &lab.desk;
    let big = "x".repeat(MOST_BYTES as usize + 1);
    // One that Git knows already. `dots` sends it as soon as anything else has changed.
    desk.put("config/b/y", &big);
    desk.put("config/b/new", &big);
    let done = desk.sync(Direction::Both);
    assert_eq!(
        (&*done.text, done.is_bad),
        ("Everything is the same already. “new” and 1 more stays here, because of its size", true)
    );
    desk.put("config/a/x", "mine\n");
    assert!(desk.state().traffic.unsent.iter().all(|change| change.is_too_large == (change.app() == "b")));
    assert!(desk.sync(Direction::Both).text.starts_with("Sent 1 change. "));
    assert_eq!((lab.on_server("config/b/y"), lab.on_server("config/a/x")), ("old\n".into(), "mine\n".into()));
    assert_eq!(desk.get("config/b/y").len(), big.len());
}

#[test]
fn somebody_else_can_be_faster() {
    let lab = Lab::new("race");
    lab.laptop.put("config/b/y", "new\n");
    lab.desk.put("config/a/x", "mine\n");
    // While the first try is on its way, the other computer sends something.
    let hook = lab.desk.repo.folder.join(".git/hooks/pre-push");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let script = format!(
        "#!/bin/sh\nrm \"$0\"\ncd '{}' && unset GIT_DIR && git commit -qam 'dots: laptop now' && git push -q origin main\n",
        lab.laptop.repo.folder.display()
    );
    fs::write(&hook, script).unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(lab.desk.sync(Direction::Both).text, "Got 1 change and sent 1");
    assert_eq!((lab.on_server("config/a/x"), lab.desk.get("config/b/y")), ("mine\n".into(), "new\n".into()));
}

// Conflicts

#[test]
fn a_conflict_is_solved_file_by_file() {
    let lab = Lab::new("conflict");
    let (desk, laptop) = (&lab.desk, &lab.laptop);
    laptop.put("config/a/x", "theirs\n");
    laptop.put("config/b/y", "theirs\n");
    laptop.put("config/b/free", "theirs\n");
    fs::remove_file(laptop.shared().join("a/x")).unwrap();
    laptop.put("config/a/x/inside", "a folder now\n");
    laptop.sync(Direction::Send);
    desk.put("config/a/x", "mine\n");
    desk.put("config/b/y", "mine\n");
    desk.put("other.nix", "mine\n");
    desk.ask().unwrap();

    let objects = || git(&desk.repo.folder, &["count-objects"]);
    let before = objects();
    let state = desk.state();
    assert_eq!((state.traffic.conflicts, objects()), (vec!["a/x".into(), "b/y".into()], before));
    let problem = desk.refusal(Direction::Both);
    assert_eq!((&*problem.title, &*problem.excerpt), ("2 files were changed on both sides", "a/x\nb/y"));
    assert_eq!((desk.get("config/b/y"), desk.status()), ("mine\n".into(), " M other.nix\n".into()));
    // Now it is in a commit, but still the same conflict.
    assert_eq!(desk.state().traffic.conflicts.len(), 2);

    let winners = vec![("a/x".into(), Winner::Theirs), ("b/y".into(), Winner::Mine)];
    let one = desk.choose(winners[..1].to_vec());
    assert_eq!(Problem::of(&desk.exchange(one).unwrap_err()).title, "“b/y” was changed on both sides");
    let done = desk.exchange(desk.choose(winners)).unwrap();
    assert_eq!(done.text, "Got 3 changes and sent 1");
    assert_eq!(desk.get("config/a/x/inside"), "a folder now\n");
    assert_eq!((desk.get("config/b/y"), desk.get("config/b/free")), ("mine\n".into(), "theirs\n".into()));
    assert_eq!((lab.on_server("config/b/y"), desk.status()), ("mine\n".into(), " M other.nix\n".into()));
    let copies = done.copies.unwrap();
    let copy = |path: &str| fs::read_to_string(copies.join(path)).unwrap();
    assert_eq!((copy("here/a/x"), copy("there/a/x/inside")), ("mine\n".into(), "a folder now\n".into()));
    assert_eq!((copy("here/b/y"), copy("there/b/y")), ("mine\n".into(), "theirs\n".into()));
    // The version that lost is still among the earlier ones.
    let by: Vec<String> =
        desk.versions(Path::new("b/y")).unwrap().iter().map(|commit| commit.author.clone()).collect();
    assert_eq!(by, ["desk", "laptop", "T"]);
    assert_eq!(laptop.sync(Direction::Both).text, "Got 1 change");
    assert_eq!(laptop.get("config/b/y"), "mine\n");
}

#[test]
fn an_answer_is_about_what_somebody_has_seen() {
    let lab = Lab::new("seen");
    let (desk, laptop) = (&lab.desk, &lab.laptop);
    desk.put("config/b/y", "mine\n");
    laptop.put("config/b/y", "first\n");
    laptop.sync(Direction::Send);
    desk.ask().unwrap();
    let order = desk.choose(vec![("b/y".into(), Winner::Mine)]);
    laptop.put("config/b/y", "second\n");
    laptop.sync(Direction::Send);
    let error = desk.exchange(order).unwrap_err();
    assert_eq!(Need::of(&error), Some(Need::Answer));
    assert_eq!(Problem::of(&error).title, "“b/y” was changed on both sides");
    assert_eq!((lab.on_server("config/b/y"), desk.get("config/b/y")), ("second\n".into(), "mine\n".into()));
    // Something else that is new does not make it another question.
    let order = desk.choose(vec![("b/y".into(), Winner::Mine)]);
    laptop.put("config/a/x", "new\n");
    laptop.sync(Direction::Send);
    desk.exchange(order).unwrap();
    assert_eq!((lab.on_server("config/b/y"), desk.get("config/a/x")), ("mine\n".into(), "new\n".into()));
}

#[test]
fn an_earlier_version_that_was_staged_is_kept() {
    let lab = Lab::new("staged");
    let desk = &lab.desk;
    desk.put("config/b/y", "staged\n");
    git(&desk.repo.folder, &["add", "config/b/y"]);
    // Without anything after that there is only one version.
    desk.put("config/a/x", "also\n");
    git(&desk.repo.folder, &["add", "config/a/x"]);
    desk.put("config/b/y", "now\n");
    let copies = desk.sync(Direction::Send).copies.unwrap();
    assert_eq!(lab.on_server("config/b/y"), "now\n");
    assert_eq!(fs::read_to_string(copies.join("staged/b/y")).unwrap(), "staged\n");
    assert!(!copies.join("staged/a").exists());
}

#[test]
fn what_comes_along_is_said() {
    let lab = Lab::new("along");
    let (desk, laptop) = (&lab.desk, &lab.laptop);
    laptop.put("config/a/x", "new\n");
    laptop.put("other.nix", "new\n");
    laptop.commit("Both");
    git(&laptop.repo.folder, &["push", "--quiet", "origin", "main"]);
    desk.ask().unwrap();
    let traffic = desk.state().traffic;
    assert_eq!((traffic.waiting.len(), traffic.along), (1, vec!["other.nix".into()]));
    assert_eq!(desk.sync(Direction::Get).text, "Got 1 change, and 1 other file of the configuration");
    assert_eq!((desk.get("other.nix"), desk.state().traffic.along.len()), ("new\n".into(), 0));
}

#[test]
fn a_link_out_of_the_repository_is_not_followed() {
    let lab = Lab::new("config-link");
    let desk = &lab.desk;
    let elsewhere = lab._folder.0.join("elsewhere");
    fs::rename(desk.shared(), &elsewhere).unwrap();
    symlink(&elsewhere, desk.shared()).unwrap();
    fs::create_dir(desk.config.join("notes")).unwrap();
    fs::write(desk.config.join("notes/file"), "mine\n").unwrap();
    assert!(desk.state().problem.unwrap().title.ends_with("repo/config is a link"));
    let adopt = Order::Adopt { name: "notes".into(), in_spite: true };
    assert!(Problem::of(&desk.obey(adopt).unwrap_err()).title.ends_with("is a link"));
    assert!(!desk.config.join("notes").is_symlink() && !elsewhere.join("notes").exists());
}

#[test]
fn one_side_deleted_what_the_other_changed() {
    for (winner, exists) in [(Winner::Mine, false), (Winner::Theirs, true)] {
        let lab = Lab::new(&format!("deleted-{exists}"));
        lab.laptop.put("config/b/y", "theirs\n");
        lab.laptop.sync(Direction::Send);
        fs::remove_file(lab.desk.shared().join("b/y")).unwrap();
        lab.desk.ask().unwrap();
        assert_eq!(lab.desk.state().traffic.conflicts, [Path::new("b/y")]);
        let winners = vec![("b/y".into(), winner)];
        lab.desk.exchange(lab.desk.choose(winners)).unwrap();
        assert_eq!(lab.desk.shared().join("b/y").exists(), exists);
        assert_eq!(lab.desk.state().traffic.unsent.len(), 0);
    }
}

#[test]
fn files_of_others_in_the_way_stay() {
    let lab = Lab::new("in-the-way");
    lab.laptop.put("other.nix", "theirs\n");
    lab.laptop.put("config/b/y", "new\n");
    lab.laptop.commit("Both");
    git(&lab.laptop.repo.folder, &["push", "--quiet", "origin", "main"]);
    lab.desk.put("other.nix", "mine\n");
    // `dots sync` leaves both versions in the file here, and says that everything worked.
    let problem = lab.desk.refusal(Direction::Both);
    assert_eq!(problem.title, "Files that you have changed are in the way");
    assert!(problem.excerpt.contains("other.nix"));
    assert_eq!((lab.desk.get("other.nix"), lab.desk.get("config/b/y")), ("mine\n".into(), "old\n".into()));

    // Once it is in a commit, it is a conflict that nobody can solve on the page for the dots.
    lab.desk.commit("Mine");
    let state = lab.desk.state();
    let title = "Files that do not belong to the dots were changed on both sides";
    assert_eq!(
        (state.problem.unwrap().title, lab.desk.refusal(Direction::Get).title),
        (title.into(), title.into())
    );
}

#[test]
fn files_that_git_ignores_stay_whatever_comes() {
    // What is here, and what the other computer sends in its place.
    for (number, (mine, theirs)) in [
        ("config/a/local", "config/a/local"),
        ("local.nix", "local.nix"),
        ("config/a/local", "config/a/local/inside"),
        ("config/a/local/inside", "config/a/local"),
    ]
    .into_iter()
    .enumerate()
    {
        // Once with a branch that only has to move on, and once with a merge.
        for is_split in [false, true] {
            let lab = Lab::new(&format!("ignored-{number}-{is_split}"));
            let (desk, laptop) = (&lab.desk, &lab.laptop);
            desk.ignore(mine);
            desk.put(mine, "mine\n");
            laptop.put(theirs, "theirs\n");
            laptop.put("config/b/y", "new\n");
            git(&laptop.repo.folder, &["add", "."]);
            laptop.commit("Both");
            git(&laptop.repo.folder, &["push", "--quiet", "origin", "main"]);
            if is_split {
                desk.put("config/a/x", "mine\n");
                desk.commit("dots: desk now");
            }
            for direction in [Direction::Get, Direction::Both] {
                let (done, changed) = desk.watch(Order::Sync(exchange(direction)));
                let problem = Problem::of(&done.unwrap_err());
                assert_eq!(problem.title, "Files that Git does not know are in the way");
                assert!(problem.excerpt.contains("local"), "{}", problem.excerpt);
                assert_eq!((desk.get(mine), desk.get("config/b/y")), ("mine\n".into(), "old\n".into()));
                assert_eq!((desk.status().as_str(), changed), ("", Changed::Nothing));
            }
            // What is here can still be sent, and once the way is free, everything comes.
            let here = desk.repo.folder.join(mine);
            fs::rename(&here, here.with_file_name("away")).unwrap();
            if mine.contains("inside") {
                fs::rename(here.with_file_name("away"), desk.shared().join("away")).unwrap();
                fs::remove_dir(here.parent().unwrap()).unwrap();
            }
            desk.sync(Direction::Get);
            assert_eq!((desk.get(theirs), desk.get("config/b/y")), ("theirs\n".into(), "new\n".into()));
        }
    }
}

#[test]
fn a_file_that_was_let_go_here_and_changed_there() {
    let lab = Lab::new("let-go-there");
    let (desk, laptop) = (&lab.desk, &lab.laptop);
    laptop.put("config/b/y", "theirs\n");
    laptop.sync(Direction::Send);
    desk.let_go("config/b/y");
    desk.put("config/b/y", "a secret\n");
    desk.ask().unwrap();
    assert_eq!(desk.state().traffic.conflicts, [Path::new("b/y")]);
    let choose = |winner| desk.choose(vec![("b/y".into(), winner)]);
    // Even then, nothing takes the place of a file that is in no commit.
    let problem = Problem::of(&desk.exchange(choose(Winner::Theirs)).unwrap_err());
    assert_eq!(problem.title, "Files that Git does not know are in the way");
    assert_eq!(
        (desk.get("config/b/y"), lab.on_server("config/b/y")),
        ("a secret\n".into(), "theirs\n".into())
    );
    desk.exchange(choose(Winner::Mine)).unwrap();
    assert_eq!(desk.get("config/b/y"), "a secret\n");
    assert_eq!(git(&lab.server, &["ls-tree", "-r", "--name-only", "main"]), "config/a/x\nother.nix\n");
}

/// Git stops in the middle of new files, and `meanwhile` happens right before that.
fn stopped(lab: &Lab, meanwhile: &str) -> (Problem, Changed) {
    let (desk, laptop) = (&lab.desk, &lab.laptop);
    let repo = &desk.repo.folder;
    let filter = repo.parent().unwrap().join("stop");
    script(&filter, &format!("cd '{}'\n{meanwhile}\nexit 1\n", repo.display()));
    git(repo, &["config", "filter.stop.smudge", filter.to_str().unwrap()]);
    git(repo, &["config", "filter.stop.clean", "cat"]);
    git(repo, &["config", "filter.stop.required", "true"]);
    fs::write(repo.join(".git/info/attributes"), "config/z filter=stop\n").unwrap();
    laptop.put("config/a/x", "1\n2\n3\n4\n5\n6\n7\n8\n9\n");
    fs::remove_file(laptop.shared().join("b/y")).unwrap();
    laptop.put("config/b/y/deep/file", "a folder now\n");
    laptop.put("config/new/deep/file", "new\n");
    symlink("deep/file", laptop.shared().join("new/link")).unwrap();
    laptop.put("config/z", "z\n");
    laptop.sync(Direction::Send);
    let (done, changed) = desk.watch(Order::Sync(exchange(Direction::Get)));
    (Problem::of(&done.unwrap_err()), changed)
}

#[test]
fn if_git_stops_half_way_everything_goes_back() {
    let lab = Lab::new("half");
    // The last file was not written to its end.
    let (problem, changed) = stopped(&lab, "grep -q 9 config/a/x && printf '1\\n2' >config/a/x");
    assert!(problem.excerpt.contains("config/z"), "{problem:?}");
    let desk = &lab.desk;
    assert_eq!((desk.get("config/a/x"), desk.get("config/b/y")), (START[0].1.into(), START[1].1.into()));
    assert!(!desk.shared().join("new").exists() && !desk.shared().join("z").exists());
    assert_eq!((desk.status().as_str(), changed), ("", Changed::Nothing));
    // So the next one sends nothing of it, and gets everything.
    git(&desk.repo.folder, &["config", "filter.stop.smudge", "cat"]);
    assert_eq!(desk.sync(Direction::Both).text, "Got 6 changes");
    assert_eq!((desk.get("config/b/y/deep/file"), desk.status()), ("a folder now\n".into(), String::new()));
}

#[test]
fn what_somebody_writes_in_the_meantime_stays() {
    let lab = Lab::new("meantime");
    let meanwhile = "echo own >config/a/x; echo own >config/new/deep/file; echo own >config/new/deep/more";
    let (problem, changed) = stopped(&lab, meanwhile);
    let desk = &lab.desk;
    for path in ["config/a/x", "config/new/deep/file", "config/new/deep/more"] {
        assert_eq!(desk.get(path), "own\n", "{path}");
    }
    assert!(problem.excerpt.starts_with("config/a/x\nconfig/new/deep/file\n\n"), "{}", problem.excerpt);
    assert!(problem.reason.ends_with("Some files are not as they were before."));
    assert!(desk.get("config/b/y") == START[1].1 && !desk.shared().join("new/link").is_symlink());
    assert_eq!(changed, Changed::Dots);
}

// Reasons why nothing goes

#[test]
fn a_repository_that_is_not_ready() {
    let lab = Lab::new("trouble");
    let (desk, repo) = (&lab.desk, &lab.desk.repo.folder);
    desk.put("config/a/x", "mine\n");
    let check = |title: &str| {
        let state = desk.state();
        assert_eq!(state.problem.unwrap().title, title);
        assert_eq!(desk.refusal(Direction::Both).title, title);
        assert_eq!(paths(&state.traffic.unsent), ["a/x"]);
    };
    git(repo, &["switch", "--quiet", "--detach"]);
    check("No branch is checked out");
    git(repo, &["switch", "--quiet", "--create", "try"]);
    check("The server does not know the branch “try”");
    git(repo, &["switch", "--quiet", "main"]);
    fs::write(repo.join(".git/MERGE_HEAD"), git(repo, &["rev-parse", "HEAD"])).unwrap();
    check("Something in the repository is only half done");
    fs::remove_file(repo.join(".git/MERGE_HEAD")).unwrap();
    git(repo, &["remote", "remove", "origin"]);
    check("The repository has no server");

    let gone = Dots { repo: Repo::at(repo.join("nowhere")), ..desk.clone() };
    assert!(gone.state().problem.unwrap().title.ends_with("is not a Git repository"));
}

#[test]
fn a_server_that_does_not_answer() {
    let lab = Lab::new("server");
    lab.desk.put("config/a/x", "mine\n");
    fs::rename(&lab.server, lab.server.with_extension("away")).unwrap();
    let problem = lab.desk.refusal(Direction::Both);
    assert!(problem.title.starts_with("There is no repository in /") && !problem.advice.is_empty());
    assert_eq!(lab.desk.status(), " M config/a/x\n");
    // Nobody is there. This port is never used.
    git(&lab.desk.repo.folder, &["remote", "set-url", "origin", "https://127.0.0.1:9/demo/dots.git"]);
    assert_eq!(lab.desk.refusal(Direction::Get).title, "There is no connection to 127.0.0.1");
    assert!(lab.desk.ask().is_err());
}

#[test]
fn an_error_says_what_is_needed() {
    let lab = Lab::new("needs");
    lab.laptop.put("config/a/x", "theirs\n");
    lab.laptop.sync(Direction::Both);
    lab.desk.put("config/a/x", "mine\n");
    let need = |direction| Need::of(&lab.desk.exchange(exchange(direction)).unwrap_err());
    assert_eq!(need(Direction::Both), Some(Need::Answer));

    let refused = |said: &str| Need::of(&trouble::with_server(&lab.desk.repo, "main", said));
    let signed_out = "fatal: could not read Username for 'https://github.com': terminal prompts disabled";
    // Only GitHub has a way to sign in from here.
    assert_eq!(refused(signed_out), None);
    git(&lab.desk.repo.folder, &["remote", "set-url", "origin", "https://github.com/demo/dots"]);
    assert_eq!(refused(signed_out), Some(Need::Login));
    assert_eq!(refused("fatal: Could not resolve host: github.com"), None);
}

#[test]
fn a_file_with_both_versions_in_it() {
    let lab = Lab::new("unmerged");
    let repo = &lab.desk.repo.folder;
    lab.desk.put("other.nix", "one\n");
    git(repo, &["stash", "--quiet"]);
    lab.desk.put("other.nix", "two\n");
    lab.desk.commit("Two");
    let mut pop = run::git(repo, &["stash", "pop", "--quiet"]);
    assert!(!pop.output().unwrap().status.success());
    let title = "other.nix has a conflict that has to be solved first";
    assert_eq!(
        (lab.desk.state().problem.unwrap().title, lab.desk.refusal(Direction::Both).title),
        (title.into(), title.into())
    );
}

// Folders in and out

#[test]
fn a_folder_comes_in_and_goes_out_again() {
    let lab = Lab::new("adopt");
    let (desk, name) = (&lab.desk, OsString::from("two words\nand a line"));
    let own = desk.config.join(&name);
    fs::create_dir_all(own.join("deep")).unwrap();
    fs::write(own.join("deep/run"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(own.join("deep/run"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink("deep/run", own.join("link")).unwrap();
    let adopt = Order::Adopt { name: name.clone(), in_spite: false };
    desk.obey(adopt.clone()).unwrap();
    // It is not in the list of the configuration, and the page has to say that.
    assert!(!desk.state().folders.iter().find(|folder| folder.name == name).unwrap().is_managed);
    assert_eq!(fs::read_link(&own).unwrap(), desk.shared().join(&name));
    assert_eq!(desk.state().traffic.unsent.len(), 2);

    // Nobody else has it, so it is gone from the repository.
    let release = Order::Release { name: name.clone() };
    desk.obey(release.clone()).unwrap();
    assert!(own.is_dir() && !own.is_symlink() && !desk.shared().join(&name).exists());
    assert_eq!(fs::metadata(own.join("deep/run")).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(fs::read_link(own.join("link")).unwrap(), Path::new("deep/run"));

    // Once it was sent, the others keep theirs.
    desk.obey(adopt).unwrap();
    desk.sync(Direction::Both);
    desk.obey(release).unwrap();
    assert!(own.is_dir() && !own.is_symlink() && desk.shared().join(&name).exists());
    assert_eq!((desk.status(), desk.state().traffic.unsent.len()), (String::new(), 0));
}

#[test]
fn what_is_replaced_is_kept() {
    let lab = Lab::new("double");
    let desk = &lab.desk;
    let own = desk.config.join("a");
    fs::create_dir(&own).unwrap();
    fs::write(own.join("x"), "own\n").unwrap();
    let done = desk.obey(Order::Link { name: "a".into() }).unwrap();
    assert_eq!(fs::read_to_string(done.copies.unwrap().join("a/x")).unwrap(), "own\n");
    assert_eq!((desk.folder("a").standing, desk.status()), (Standing::Linked, String::new()));

    // The other way round, the one of this computer wins.
    fs::create_dir(desk.config.join("b")).unwrap();
    fs::write(desk.config.join("b/z"), "own\n").unwrap();
    let done = desk.obey(Order::Adopt { name: "b".into(), in_spite: false }).unwrap();
    assert_eq!(fs::read_to_string(done.copies.unwrap().join("repository/b/y")).unwrap(), "old\n");
    assert_eq!(paths(&desk.state().traffic.unsent), ["b/y", "b/z"]);
}

#[test]
fn orders_that_make_no_sense_change_nothing() {
    let lab = Lab::new("refused");
    let desk = &lab.desk;
    let title = |order: Order| Problem::of(&desk.obey(order).unwrap_err()).title;
    for name in ["", "..", ".", "a/b", "/etc", "nothing"] {
        assert!(title(Order::Link { name: name.into() }).starts_with("There is no folder"), "{name}");
        assert!(title(Order::Adopt { name: name.into(), in_spite: true }).starts_with("There is no folder"));
    }
    symlink("/dev", desk.config.join("a")).unwrap();
    assert_eq!(title(Order::Link { name: "a".into() }), "“a” is a link to another place");
    assert_eq!(title(Order::Release { name: "a".into() }), "“a” does not come from the repository");
    assert_eq!(title(Order::Adopt { name: "a".into(), in_spite: true }), "“a” is no folder of this computer");
    // A link that leads nowhere is in nobody's way.
    symlink("/nowhere", desk.config.join("b")).unwrap();
    desk.obey(Order::Link { name: "b".into() }).unwrap();
    assert_eq!(desk.folder("b").standing, Standing::Linked);

    fs::create_dir_all(desk.config.join("gh")).unwrap();
    fs::write(desk.config.join("gh/hosts.yml"), "oauth_token: gho_abcdef123456\n").unwrap();
    let problem = Problem::of(&desk.obey(Order::Adopt { name: "gh".into(), in_spite: false }).unwrap_err());
    assert_eq!(problem.title, "“gh” is better left out");
    assert!(problem.excerpt.contains("Line 1 of “hosts.yml”") && !problem.excerpt.contains("gho_"));
    fs::create_dir_all(desk.config.join("c/.git")).unwrap();
    assert_eq!(
        title(Order::Adopt { name: "c".into(), in_spite: true }),
        "“c” is a Git repository of its own"
    );
    assert_eq!(desk.status(), "");
}

#[test]
fn nobody_says_that_nothing_was_changed_if_something_was() {
    let lab = Lab::new("changed");
    let both = || Order::Sync(exchange(Direction::Both));
    lab.laptop.put("config/b/y", "new\n");
    lab.laptop.sync(Direction::Both);
    // As long as another program works with the repository, Git does not even begin.
    let lock = lab.desk.repo.folder.join(".git/index.lock");
    fs::write(&lock, "").unwrap();
    let (done, changed) = lab.desk.watch(Order::Sync(exchange(Direction::Get)));
    let title = Problem::of(&done.unwrap_err()).title;
    assert_eq!((&*title, changed), ("Something else is working with the repository", Changed::Nothing));
    fs::remove_file(lock).unwrap();
    let hook = lab.server.join("hooks/pre-receive");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    // Nothing goes, but something came.
    lab.desk.put("config/a/x", "mine\n");
    let (done, changed) = lab.desk.watch(both());
    let problem = Problem::of(&done.unwrap_err());
    assert_eq!(problem.title, "The server does not take changes to this branch");
    assert_eq!((lab.desk.get("config/b/y").as_str(), changed), ("new\n", Changed::Dots));
    // The commit is there already, so the next try really changes nothing.
    assert_eq!(lab.desk.watch(both()).1, Changed::Nothing);

    let own = lab.desk.config.join("c");
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("x"), "1").unwrap();
    let name = || OsString::from("c");
    for (order, changed) in [
        (Order::Link { name: name() }, Changed::Nothing),
        (Order::Release { name: name() }, Changed::Nothing),
        (Order::Adopt { name: name(), in_spite: false }, Changed::Dots),
        (Order::Adopt { name: name(), in_spite: false }, Changed::Nothing),
        (Order::Release { name: name() }, Changed::Dots),
        (Order::Link { name: "a".into() }, Changed::Dots),
        (Order::TakeBack { path: "b".into(), commit: "HEAD~2".into() }, Changed::Dots),
        (Order::TakeBack { path: "b".into(), commit: "HEAD~2".into() }, Changed::Nothing),
    ] {
        let shown = format!("{order:?}");
        assert_eq!(lab.desk.watch(order).1, changed, "{shown}");
    }
}

#[test]
fn a_folder_that_cannot_be_copied_stays() {
    let lab = Lab::new("broken");
    let own = lab.desk.config.join("c");
    fs::create_dir(&own).unwrap();
    fs::write(own.join("x"), "x").unwrap();
    // Nothing can be written there.
    fs::remove_dir_all(lab.desk.shared()).unwrap();
    fs::write(lab.desk.shared(), "").unwrap();
    let problem =
        Problem::of(&lab.desk.obey(Order::Adopt { name: "c".into(), in_spite: false }).unwrap_err());
    assert_eq!(problem.title, "“c” could not be taken in");
    assert!(problem.excerpt.contains("Not a directory"), "{}", problem.excerpt);
    assert_eq!(lab.desk.folder("c").standing, Standing::Here);
}

#[test]
fn the_automatic_sync_can_be_switched() {
    let lab = Lab::new("switch");
    assert_eq!(lab.desk.obey(Order::Automatic(true)).unwrap().text, "Automatic sync is on");
    assert!(lab.desk.state().is_automatic);
    lab.desk.obey(Order::Automatic(false)).unwrap();
    assert!(!lab.desk.state().is_automatic);
    assert_eq!(apps("REPO='/x y'\nAPPS='one two'\n"), ["one", "two"]);
    let log = "1798230071.123 desk dots[1]: dots: conflict between local and remote config; auto-sync switched off. Resolve in /x\n\
               1798230371.5 desk systemd[1]: Finished Synchronise.\n";
    assert_eq!((gave_up(log), gave_up("")), (Some(1_798_230_071), None));
}

// Earlier versions

#[test]
fn an_earlier_version_comes_back_as_a_new_change() {
    let lab = Lab::new("versions");
    let desk = &lab.desk;
    desk.put("config/a/x", "second\n");
    desk.put("config/a/added", "later\n");
    desk.sync(Direction::Both);
    desk.put("config/a/x", "not sent\n");
    desk.put("config/a/loose", "nobody knows it\n");
    desk.put("other.nix", "mine\n");
    let versions = desk.versions(Path::new("a")).unwrap();
    assert_eq!(versions.iter().map(|one| one.computer()).collect::<Vec<_>>(), [Some("desk"), None]);
    let first = versions[1].id.clone();
    let changes = desk.since(&first, Path::new("a")).unwrap();
    assert_eq!(paths(&changes), ["a/added", "a/loose", "a/x"]);
    assert_eq!(
        changes.iter().map(Change::kind).collect::<Vec<_>>(),
        [Kind::Removed, Kind::Removed, Kind::Changed]
    );
    let pieces = desk.lines(&changes[2]).unwrap().unwrap();
    assert!(
        pieces[0].lines.contains(&(Side::Removed, "not sent".into()))
            && pieces[0].lines.contains(&(Side::Added, "7".into()))
    );

    // One file alone, then the whole folder.
    let back = |path: &str| desk.obey(Order::TakeBack { path: path.into(), commit: first.clone() }).unwrap();
    let done = back("a/x");
    assert_eq!((desk.get("config/a/x"), desk.get("config/a/added")), (START[0].1.into(), "later\n".into()));
    assert_eq!(fs::read_to_string(done.copies.unwrap().join("a/x")).unwrap(), "not sent\n");
    let copies = back("a").copies.unwrap();
    assert!(!desk.shared().join("a/added").exists() && !desk.shared().join("a/loose").exists());
    assert_eq!(fs::read_to_string(copies.join("a/loose")).unwrap(), "nobody knows it\n");
    assert_eq!(back("a").text, "It looks like that already");
    assert_eq!(desk.status(), " D config/a/added\n M config/a/x\n M other.nix\n");
    desk.sync(Direction::Both);
    assert_eq!(lab.sent().len(), 3);
    assert_eq!(desk.versions(Path::new("a/added")).unwrap().len(), 2);
}

#[test]
fn what_git_does_not_name_is_kept_before_an_earlier_version_comes_back() {
    let lab = Lab::new("kept");
    let desk = &lab.desk;
    for path in ["config/a/state", "config/a/themes/one", "config/a/themes/two", "config/a/conf"] {
        desk.put(path, "then\n");
    }
    desk.sync(Direction::Both);
    // Now there is something else in the place of each of them, and Git ignores it all.
    desk.let_go("config/a/state");
    desk.let_go("config/a/themes");
    desk.let_go("config/a/conf");
    desk.sync(Direction::Both);
    desk.put("config/a/state", "months of work\n");
    let outside = desk.config.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("one"), "outside\n").unwrap();
    fs::remove_dir_all(desk.shared().join("a/themes")).unwrap();
    symlink(&outside, desk.shared().join("a/themes")).unwrap();
    fs::remove_file(desk.shared().join("a/conf")).unwrap();
    desk.put("config/a/conf/inside", "a folder now\n");

    let then = desk.versions(Path::new("a")).unwrap()[1].id.clone();
    let changes = desk.since(&then, Path::new("a")).unwrap();
    assert_eq!(paths(&changes), ["a/conf", "a/state", "a/themes/one", "a/themes/two"]);
    assert_eq!(changes.iter().map(|one| one.is_kept).collect::<Vec<_>>(), [false, true, false, false]);
    let copies = desk.obey(Order::TakeBack { path: "a".into(), commit: then }).unwrap().copies.unwrap();
    for change in &changes {
        assert_eq!(desk.get(&format!("config/{}", change.path.display())), "then\n");
    }
    let copy = |path: &str| fs::read_to_string(copies.join(path)).unwrap();
    assert_eq!(
        (copy("a/state"), copy("a/conf/inside")),
        ("months of work\n".into(), "a folder now\n".into())
    );
    assert_eq!(fs::read_link(copies.join("a/themes")).unwrap(), outside);
    assert_eq!(fs::read_to_string(outside.join("one")).unwrap(), "outside\n");
}

#[test]
fn orders_can_be_written_down() {
    use std::os::unix::ffi::OsStringExt;
    let name = OsString::from_vec(b"no text \xff\n".to_vec());
    for order in [
        Order::Sync(Exchange {
            winners: vec![(name.clone(), Winner::Mine)],
            agreed: vec!["abc".into()],
            ..Exchange::default()
        }),
        Order::Adopt { name: name.clone(), in_spite: true },
        Order::TakeBack { path: name, commit: "abc".into() },
        Order::Automatic(true),
    ] {
        assert!(!order.title().is_empty() && !order.steps().is_empty());
        let text = serde_json::to_string(&Task::Dots(order.clone())).unwrap();
        assert_eq!(serde_json::from_str::<Task>(&text).unwrap(), Task::Dots(order));
    }
}

/// Whether both of them understand each other: `REAL_DOTS=/path/to/dots cargo test real_command -- --ignored`
#[test]
#[ignore = "It needs the command itself"]
fn the_real_command_and_this_work_together() {
    let real = std::env::var("REAL_DOTS").unwrap();
    let mut lab = Lab::new("real");
    for dots in [&mut lab.desk, &mut lab.laptop] {
        let place = dots.config.parent().unwrap().to_path_buf();
        let conf = format!("REPO='{}'\nAPPS='a b'\n", dots.repo.folder.display());
        fs::write(place.join("conf"), conf).unwrap();
        let script = format!(
            "#!/bin/sh\ncd '{}'\nexport HOME=\"$PWD/home\" XDG_CONFIG_HOME=\"$PWD/home\" XDG_STATE_HOME=\"$PWD/state\" \
             DOTS_CONF=\"$PWD/conf\"\nexec '{real}' \"$@\"\n",
            place.display()
        );
        fs::write(&dots.program, script).unwrap();
        dots.switch = place.join("state/dots/auto-sync");
    }
    let (desk, laptop) = (&lab.desk, &lab.laptop);
    let tell = |dots: &Dots, what: &str| {
        let output = Command::new(&dots.program).arg(what).output().unwrap();
        (output.status.success(), String::from_utf8([output.stdout, output.stderr].concat()).unwrap())
    };

    // A link is a link, whoever has made it.
    desk.obey(Order::Link { name: "a".into() }).unwrap();
    assert!(tell(desk, "status").1.contains("a            linked"));
    assert!(tell(laptop, "link").0);
    assert_eq!(
        (laptop.folder("a").standing, laptop.folder("b").standing),
        (Standing::Linked, Standing::Linked)
    );
    laptop.obey(Order::Automatic(true)).unwrap();
    assert!(laptop.is_automatic());

    // Different lines of one file, once brought together here and once by the command.
    laptop.put("config/a/x", "one\n2\n3\n4\n5\n6\n7\n");
    assert!(tell(laptop, "auto").0);
    desk.put("config/a/x", "1\n2\n3\n4\n5\n6\nseven\n");
    desk.sync(Direction::Both);
    laptop.put("config/b/y", "new\n");
    assert!(tell(laptop, "auto").0);
    desk.sync(Direction::Get);
    assert_eq!(
        (desk.get("config/a/x"), desk.get("config/b/y")),
        ("one\n2\n3\n4\n5\n6\nseven\n".into(), "new\n".into())
    );
    let computer = desk.versions(Path::new("b")).unwrap()[0].computer().map(str::to_string);
    assert_eq!(computer.unwrap(), fs::read_to_string("/proc/sys/kernel/hostname").unwrap().trim());

    // The command gives up, and here the conflict is solved.
    desk.put("config/b/y", "desk\n");
    desk.sync(Direction::Both);
    laptop.put("config/b/y", "laptop\n");
    let (is_good, said) = tell(laptop, "auto");
    assert!(!is_good && !laptop.is_automatic());
    let log: String = said.lines().map(|line| format!("1798230071.5 x dots[1]: {line}\n")).collect();
    assert_eq!(gave_up(&log), Some(1_798_230_071));
    assert_eq!(laptop.state().traffic.conflicts, [Path::new("b/y")]);
    let winners = vec![("b/y".into(), Winner::Mine)];
    laptop.exchange(laptop.choose(winners)).unwrap();
    laptop.obey(Order::Automatic(true)).unwrap();
    assert!(tell(laptop, "auto").0 && tell(desk, "sync").0);
    assert_eq!(desk.get("config/b/y"), "laptop\n");
}
