//! Everything that runs. Most of the time of a look goes into this, so it only reads what can have changed: a process
//! that has not worked has not done anything else either.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use super::{
    clients::{Clients, Files},
    gpu::Card,
    kernel::{self, Reader, Tree},
    origin::Origin,
    program::{self, Program},
};

/// A process that has done nothing for this many looks is only read in every fourth one.
const QUIET: u32 = 3;
const REST: u64 = 4;
/// Even without any work, everything is read again after this many looks. The kernel can move memory away by itself.
const LONG: u64 = 64;

/// The number of a process is used again after its end, but not with the same start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Id {
    pub number: u32,
    /// In steps of the kernel since the computer started.
    pub start: u64,
}

/// What a process needs. Where the kernel only tells the owner, others have nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    /// Of the whole processor, from 0 to 1.
    pub processor: f64,
    /// Bytes that belong to it alone. What it shares with others would count several times.
    pub memory: u64,
    pub threads: u32,
    /// Of a graphics card, from 0 to 1, and bytes of its memory.
    pub graphics: Option<f64>,
    pub video_memory: Option<u64>,
    /// Bytes per second from and to disks.
    pub read: Option<f64>,
    pub written: Option<f64>,
}

impl Usage {
    pub fn plus(self, other: Self) -> Self {
        fn sum<T: std::ops::Add<Output = T>>(one: Option<T>, other: Option<T>) -> Option<T> {
            match (one, other) {
                (Some(one), Some(other)) => Some(one + other),
                (one, other) => one.or(other),
            }
        }
        Self {
            processor: self.processor + other.processor,
            memory: self.memory + other.memory,
            threads: self.threads + other.threads,
            graphics: sum(self.graphics, other.graphics).map(|busy| busy.min(1.0)),
            video_memory: sum(self.video_memory, other.video_memory),
            read: sum(self.read, other.read),
            written: sum(self.written, other.written),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub id: Id,
    pub parent: u32,
    /// What it is among others of the same program, such as "renderer".
    pub title: Arc<str>,
    /// How it was started. Empty for parts of the kernel.
    pub command: Arc<str>,
    pub user: Arc<str>,
    /// It belongs to the user of this program, who can end it.
    pub is_own: bool,
    pub is_kernel: bool,
    /// Somebody has told it to stand still.
    pub is_halted: bool,
    pub program: Arc<Program>,
    pub origin: Origin,
    /// Seconds since 1970.
    pub started: i64,
    pub usage: Usage,
}

struct Known {
    process: Process,
    /// As the kernel calls it. If this changes, it runs something else.
    name: String,
    /// What it runs, if that can be seen.
    file: Option<String>,
    is_new: bool,
    ticks: u64,
    looked: Instant,
    /// How many looks in a row it did nothing.
    quiet: u32,
    /// Bytes read and written, and when that was.
    disk: Option<(Instant, [u64; 2])>,
    files: Files,
}

pub struct Table {
    tools: Tools,
    known: BTreeMap<u32, Known>,
    clients: Clients,
    round: u64,
    before: Option<Instant>,
    /// How many threads there were, and the number that the last one got.
    crowd: Option<String>,
}

/// What it takes to read about one process.
struct Tools {
    tree: Tree,
    reader: Reader,
    users: Users,
    /// The user of this program.
    own: u32,
    /// Steps of the kernel in a second, and bytes in a page of memory.
    steps: f64,
    page: u64,
}

/// What is the same for all processes in one look.
struct Look {
    now: Instant,
    before: Option<Instant>,
    /// Seconds since the start of the computer, and that start in seconds since 1970.
    uptime: f64,
    born: f64,
    /// How many threads the processor has.
    width: f64,
}

impl Table {
    pub fn new(tree: Tree) -> Self {
        // Safety: these only read numbers.
        let (own, steps, page) =
            unsafe { (libc::getuid(), libc::sysconf(libc::_SC_CLK_TCK), libc::sysconf(libc::_SC_PAGESIZE)) };
        let clients = Clients::new(tree.clone());
        let (reader, users) = (Reader::new(tree.clone()), Users::new(tree.clone()));
        let tools = Tools { tree, reader, users, own, steps: steps.max(1) as f64, page: page.max(1) as u64 };
        Self { tools, known: BTreeMap::new(), clients, round: 0, before: None, crowd: None }
    }

    /// Everything that runs, by its number. The first time, how busy a process is means how busy it was since it
    /// started. After that it is about the time since the last look. `width` is how many threads the processor has.
    pub fn look(&mut self, width: usize, cards: &[Card]) -> Vec<Process> {
        let uptime = self.tools.tree.text("proc/uptime");
        let uptime = uptime.split(' ').next().and_then(|text| text.parse().ok()).unwrap_or(0.0);
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        let now = Instant::now();
        let before = self.before.replace(now);
        let look = Look { now, before, uptime, born: time - uptime, width: width.max(1) as f64 };
        self.round += 1;

        for number in self.numbers() {
            self.read(number, &look);
        }

        self.clients.start(cards);
        for (number, known) in self.known.iter_mut().filter(|(_, known)| known.process.is_own) {
            let did_work = known.quiet == 0;
            let seen = self.clients.look(*number, &mut known.files, did_work, &mut self.tools.reader);
            known.process.usage.graphics = seen.map(|seen| seen.busy);
            known.process.usage.video_memory = seen.map(|seen| seen.memory);
        }
        self.known.values().map(|known| known.process.clone()).collect()
    }

    /// Reads all of them in the next look, also those that have done nothing for a while.
    pub fn wake(&mut self) {
        self.known.values_mut().for_each(|known| known.quiet = 0);
    }

    /// How busy each card is with programs of the user, for cards that do not say more.
    pub fn work_on_cards(&self) -> impl Iterator<Item = f64> {
        self.clients.work_on_cards()
    }

    /// The numbers of everything that runs. Those that are gone are forgotten.
    fn numbers(&mut self) -> Vec<u32> {
        // "0.52 0.61 0.60 2/1571 48213". If nobody came, and there are as many as before, nobody has left either.
        let crowd = self.tools.tree.text("proc/loadavg").split_once('/').map(|(_, crowd)| crowd.to_string());
        if crowd.is_some() && crowd == self.crowd {
            return self.known.keys().copied().collect();
        }
        self.crowd = crowd;
        let entries = fs::read_dir(self.tools.tree.at("proc")).into_iter().flatten().flatten();
        let numbers = entries.filter_map(|entry| entry.file_name().to_str()?.parse().ok());
        let mut numbers: Vec<u32> = numbers.collect();
        numbers.sort_unstable();
        self.known.retain(|number, _| numbers.binary_search(number).is_ok());
        numbers
    }

    fn read(&mut self, number: u32, look: &Look) {
        // Not all of them in the same look.
        let turn = self.round + u64::from(number);
        let known = self.known.get_mut(&number);
        if known.as_ref().is_some_and(|known| known.quiet >= QUIET && !turn.is_multiple_of(REST)) {
            return;
        }
        let text = self.tools.reader.read(format_args!("proc/{number}/stat"));
        match text.as_deref().and_then(Stat::of) {
            None => _ = self.known.remove(&number),
            Some(stat) => match known.filter(|known| known.process.id.start == stat.start) {
                Some(known) => self.tools.update(known, stat, turn.is_multiple_of(LONG), look),
                None => _ = self.known.insert(number, self.tools.meet(number, stat, look)),
            },
        }
    }
}

impl Tools {
    /// Somebody new.
    fn meet(&mut self, number: u32, stat: Stat, look: &Look) -> Known {
        let started = stat.start as f64 / self.steps;
        // One that came since the last look has done everything since then.
        let seconds = look.before.map_or(look.uptime - started, |before| seconds(look.now, before));
        let processor = stat.ticks as f64 / self.steps / seconds.max(0.01) / look.width;
        let usage = Usage { processor: processor.min(1.0), threads: stat.threads, ..Usage::default() };
        let process = Process {
            id: Id { number, start: stat.start },
            parent: stat.parent,
            is_kernel: stat.is_kernel,
            is_halted: stat.is_halted,
            started: (look.born + started) as i64,
            usage,
            ..Process::default()
        };
        let mut known = Known {
            process,
            name: stat.name,
            file: None,
            is_new: true,
            ticks: stat.ticks,
            looked: look.now,
            quiet: 0,
            disk: None,
            files: Files::default(),
        };
        self.identify(&mut known);
        self.weigh(&mut known, look.now);
        known
    }

    fn update(&mut self, known: &mut Known, stat: Stat, is_thorough: bool, look: &Look) {
        let work = stat.ticks.saturating_sub(known.ticks) as f64 / self.steps;
        known.quiet = if work > 0.0 { 0 } else { known.quiet + 1 };
        let usage = &mut known.process.usage;
        usage.processor = (work / seconds(look.now, known.looked) / look.width).min(1.0);
        usage.threads = stat.threads;
        known.process.is_halted = stat.is_halted;
        (known.process.parent, known.ticks, known.looked) = (stat.parent, stat.ticks, look.now);
        // For a moment, a new process is a copy of its parent. And a few programs replace themselves with a newer
        // version of the same name.
        let is_other = known.name != stat.name
            || known.is_new
            || is_thorough && known.process.is_own && known.file != self.file(known.process.id.number);
        if is_other {
            (known.name, known.is_new) = (stat.name, false);
            self.identify(known);
        }
        if work > 0.0 || is_thorough {
            self.weigh(known, look.now);
        } else if known.disk.is_some() {
            (known.process.usage.read, known.process.usage.written) = (Some(0.0), Some(0.0));
        }
    }

    fn file(&self, number: u32) -> Option<String> {
        let file = fs::read_link(self.tree.at(format!("proc/{number}/exe"))).ok()?;
        let file = file.to_string_lossy();
        // The kernel adds this if the file is gone.
        Some(file.strip_suffix(" (deleted)").unwrap_or(&file).to_string())
    }

    /// Finds out what it is.
    fn identify(&mut self, known: &mut Known) {
        let (process, name) = (&mut known.process, &known.name);
        let number = process.id.number;
        // The folder belongs to whom the process works for, even where the files in it do not.
        let owner = fs::metadata(self.tree.at(format!("proc/{number}"))).map_or(0, |data| data.uid());
        process.user = self.users.name(owner);
        if process.is_kernel {
            process.title = name.as_str().into();
            process.program = Arc::new(Program::of_kernel(name));
            return;
        }
        process.is_own = owner == self.own;
        known.file = if process.is_own { self.file(number) } else { None };
        let line = self.reader.read(format_args!("proc/{number}/cmdline")).unwrap_or_default();
        let arguments = program::arguments(&line);
        let program = Program::of(name, known.file.as_deref(), &arguments);
        process.title = program::title(name, &arguments, &program).into();
        process.command = arguments.join(" ").into();
        let is_outside = program.package.is_none() && known.file.is_some();
        process.origin = if is_outside { Origin::Outside } else { Origin::Unknown };
        process.program = Arc::new(program);
    }

    /// Finds out how much memory it has, and how much it reads and writes.
    fn weigh(&mut self, known: &mut Known, now: Instant) {
        let process = &mut known.process;
        if process.is_kernel {
            return;
        }
        let number = process.id.number;
        if let Some(text) = self.reader.read(format_args!("proc/{number}/statm")) {
            let mut pages =
                text.split_ascii_whitespace().skip(1).map(|text| text.parse::<u64>().unwrap_or(0));
            let (all, shared) = (pages.next().unwrap_or(0), pages.next().unwrap_or(0));
            process.usage.memory = all.saturating_sub(shared) * self.page;
        }
        if !process.is_own {
            return;
        }
        let Some(text) = self.reader.read(format_args!("proc/{number}/io")) else { return };
        let bytes = ["read_bytes", "write_bytes"]
            .map(|name| kernel::field(&text, name).and_then(|text| text.parse::<u64>().ok()).unwrap_or(0));
        let speeds = known.disk.map_or([0.0; 2], |(then, before)| {
            [0, 1].map(|place| bytes[place].saturating_sub(before[place]) as f64 / seconds(now, then))
        });
        [process.usage.read, process.usage.written] = speeds.map(Some);
        known.disk = Some((now, bytes));
    }
}

fn seconds(now: Instant, before: Instant) -> f64 {
    now.duration_since(before).as_secs_f64().max(0.001)
}

/// Who a process works for right now, and nobody if it is a part of the kernel. Nothing at all if it is gone, whatever
/// has its number by now.
pub fn owner(id: Id) -> Option<Option<u32>> {
    let folder = Path::new("/proc").join(id.number.to_string());
    let owner = fs::metadata(&folder).ok()?.uid();
    let stat = Stat::of(&kernel::text(folder.join("stat"))).filter(|stat| stat.start == id.start)?;
    Some((!stat.is_kernel).then_some(owner))
}

#[cfg(test)]
pub fn is_halted(id: Id) -> Option<bool> {
    let stat = Stat::of(&kernel::text(format!("/proc/{}/stat", id.number)))?;
    (stat.start == id.start).then_some(stat.is_halted)
}

#[cfg(test)]
pub fn start(stat: &str) -> Option<u64> {
    Stat::of(stat).map(|stat| stat.start)
}

/// What is needed of `/proc/<pid>/stat`.
#[derive(Debug, PartialEq)]
struct Stat {
    name: String,
    parent: u32,
    is_kernel: bool,
    is_halted: bool,
    /// Steps of the kernel in which it worked.
    ticks: u64,
    threads: u32,
    start: u64,
}

impl Stat {
    /// Nothing for a process that has ended and only waits for its parent to notice.
    fn of(text: &str) -> Option<Self> {
        const KERNEL: u64 = 0x0020_0000;
        // The name can have anything in it, even brackets.
        let (start, rest) = text.rsplit_once(')')?;
        let (_, name) = start.split_once('(')?;
        let mut fields = rest.split_ascii_whitespace();
        let state = fields.next()?;
        // Every call skips some of them, so they have to be in this order.
        let mut number = |skip: usize| fields.nth(skip)?.parse::<u64>().ok();
        let (parent, flags) = (number(0)? as u32, number(4)?);
        let ticks = number(4)? + number(0)?;
        let (threads, start) = (number(4)? as u32, number(1)?);
        let is_alive = !matches!(state, "Z" | "X" | "x");
        is_alive.then(|| Self {
            name: name.into(),
            parent,
            is_kernel: flags & KERNEL != 0,
            is_halted: state == "T",
            ticks,
            threads,
            start,
        })
    }
}

/// The names behind the numbers of users.
struct Users {
    tree: Tree,
    names: HashMap<u32, Arc<str>>,
}

impl Users {
    fn new(tree: Tree) -> Self {
        Self { tree, names: HashMap::new() }
    }

    fn name(&mut self, number: u32) -> Arc<str> {
        if let Some(name) = self.names.get(&number) {
            return name.clone();
        }
        let accounts = self.tree.text("etc/passwd");
        let line = |line: &str| {
            let mut fields = line.split(':');
            let name = fields.next()?;
            (fields.nth(1)?.parse() == Ok(number)).then(|| name.to_string())
        };
        // Some services get a user for as long as they run, and systemd has a list of these.
        let link = self.tree.at(format!("run/systemd/dynamic-uid/direct:{number}"));
        let for_now = || Some(fs::read_link(link).ok()?.to_string_lossy().into_owned());
        let name = accounts.lines().find_map(line).or_else(for_now).unwrap_or_else(|| number.to_string());
        // The many users that build for Nix are one for everybody else.
        let is_builder = name.strip_prefix("nixbld").is_some_and(|rest| rest.parse::<u32>().is_ok());
        let name: Arc<str> = if is_builder { "nixbld".into() } else { name.into() };
        self.names.insert(number, name.clone());
        name
    }
}

#[cfg(test)]
pub mod tests {
    use std::{thread, time::Duration};

    use super::*;
    use crate::engine::{gpu, kernel::tests::Computer};

    /// Writes everything about one process. `ticks` are hundredths of a second.
    pub fn run(
        computer: &Computer,
        number: u32,
        name: &str,
        parent: u32,
        flags: u64,
        ticks: u64,
        start: u64,
    ) {
        let half = ticks / 2;
        let stat = format!(
            "{number} ({name}) S {parent} 1 1 0 -1 {flags} 9 0 0 0 {half} {} 0 0 20 0 3 0 {start} 999 88 7\n",
            ticks - half
        );
        computer.write_all(
            &format!("proc/{number}"),
            &[
                ("stat", &stat),
                ("statm", "9000 700 200 1 0 5 0\n"),
                ("io", &format!("rchar: 9\nread_bytes: {}\nwrite_bytes: 4096\n", ticks * 1000)),
            ],
        );
    }

    fn computer(name: &str) -> Computer {
        let computer = Computer::new(name);
        computer.write("proc/uptime", "1000.00 9000.00\n");
        // Whoever runs the test, all files belong to them.
        let own = unsafe { libc::getuid() };
        computer
            .write("etc/passwd", format!("demo:x:{own}:100::/home/demo:/bin/sh\nnixbld7:x:30007:1::/:/x\n"));
        run(&computer, 2, "kthreadd", 0, 0x20_8040, 0, 0);
        run(&computer, 40, "firefox", 1, 0x40_0100, 5000, 90_000);
        computer.link("proc/40/exe", "/opt/firefox/firefox (deleted)");
        computer.write("proc/40/cmdline", "firefox\0--new-window\0");
        computer.write("proc/self/stat", "not a number\n");
        computer
    }

    fn by_number(list: &[Process], number: u32) -> &Process {
        list.iter().find(|process| process.id.number == number).unwrap()
    }

    #[test]
    fn a_line_of_the_kernel() {
        let line = |name: &str, state: char| {
            format!("77 ({name}) {state} 4 1 1 0 -1 2129984 9 0 0 0 30 12 0 0 20 0 5 0 4321 999 88 7\n")
        };
        let stat = Stat::of(&line("a) R (b", 'S')).unwrap();
        let wanted = Stat {
            name: "a) R (b".into(),
            parent: 4,
            is_kernel: true,
            is_halted: false,
            ticks: 42,
            threads: 5,
            start: 4321,
        };
        assert_eq!(stat, wanted);
        // One that a debugger looks at does not stand still because somebody wanted that.
        assert!(
            Stat::of(&line("sh", 'T')).unwrap().is_halted && !Stat::of(&line("sh", 't')).unwrap().is_halted
        );
        // One that has ended, and lines that are cut off.
        assert_eq!(Stat::of(&line("sh", 'Z')), None);
        assert_eq!((Stat::of(""), Stat::of("77 (sh) S 4 1")), (None, None));
    }

    #[test]
    fn a_guess_first_and_then_the_truth() {
        let computer = computer("processes");
        let mut table = Table::new(computer.0.clone());
        let start = Instant::now();
        let first = table.look(4, &[]);
        assert_eq!(first.iter().map(|process| process.id.number).collect::<Vec<_>>(), [2, 40]);
        let kernel = by_number(&first, 2);
        assert!(kernel.is_kernel && !kernel.is_own && &*kernel.program.family == "kernel");
        let firefox = by_number(&first, 40);
        // It has worked for 50 of its 100 seconds, on one of four threads.
        assert!((firefox.usage.processor - 0.125).abs() < 1e-6);
        assert_eq!((firefox.usage.memory, firefox.usage.threads), (500 * table.tools.page, 3));
        assert_eq!((firefox.usage.read, firefox.usage.written), (Some(0.0), Some(0.0)));
        assert_eq!((&*firefox.user, &*firefox.title, firefox.is_own), ("demo", "firefox", true));
        assert_eq!((&*firefox.command, &firefox.origin), ("firefox --new-window", &Origin::Outside));
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        assert!((time - 100 - firefox.started).abs() <= 1);

        thread::sleep(Duration::from_millis(100));
        run(&computer, 40, "firefox", 1, 0x40_0100, 5010, 90_000);
        // This one is new, so all of its work was done since the last look.
        run(&computer, 41, "make", 40, 0x40_0000, 10, 99_999);
        let second = table.look(4, &[]);
        let passed = start.elapsed().as_secs_f64();
        for number in [40, 41] {
            let part = by_number(&second, number).usage.processor;
            assert!((0.1 / passed / 4.0..=0.25).contains(&part), "{part}");
        }
        let read = by_number(&second, 40).usage.read.unwrap();
        assert!((10_000.0 / passed..=100_000.0).contains(&read), "{read}");
        computer.remove("proc/40");
        assert_eq!(table.look(4, &[]).len(), 2);
    }

    #[test]
    fn the_list_is_only_read_if_it_can_have_changed() {
        let computer = computer("crowd");
        let mut table = Table::new(computer.0.clone());
        computer.write("proc/loadavg", "0.52 0.61 0.60 2/1571 48213\n");
        assert_eq!(table.look(1, &[]).len(), 2);
        run(&computer, 41, "make", 40, 0, 10, 99_999);
        // More of them work, but nobody came.
        computer.write("proc/loadavg", "0.55 0.61 0.60 3/1571 48213\n");
        assert_eq!(table.look(1, &[]).len(), 2);
        computer.write("proc/loadavg", "0.55 0.61 0.60 3/1572 48214\n");
        assert_eq!(table.look(1, &[]).len(), 3);
    }

    #[test]
    fn a_number_can_get_a_new_owner() {
        let computer = computer("numbers");
        let mut table = Table::new(computer.0.clone());
        let before = by_number(&table.look(1, &[]), 40).id;
        run(&computer, 40, "zed", 1, 0, 3, 95_000);
        computer.link("proc/40/exe", "/opt/zed");
        computer.write("proc/40/cmdline", "zed\0");
        let after = table.look(1, &[]);
        assert_ne!(by_number(&after, 40).id, before);
        assert_eq!(by_number(&after, 40).program.name, "zed");
        // The same process, but it runs something else now.
        run(&computer, 40, "fish", 1, 0, 4, 95_000);
        computer.link("proc/40/exe", "/opt/fish");
        computer.write("proc/40/cmdline", "fish\0");
        assert_eq!(by_number(&table.look(1, &[]), 40).program.name, "fish");
    }

    #[test]
    fn who_does_nothing_is_left_alone() {
        let computer = computer("quiet");
        let mut table = Table::new(computer.0.clone());
        let guard = gpu::tests::Guard::new(&computer.0.at("proc/40"));
        // The first look, the second with everything again, and two in which nothing happens.
        (0..4).for_each(|_| _ = table.look(1, &[]));
        guard.opened();
        let opened = (0..8).map(|_| {
            table.look(1, &[]);
            guard.opened()
        });
        let opened: Vec<_> = opened.filter(|opened| !opened.is_empty()).collect();
        assert_eq!((opened.len(), opened.iter().flatten().all(|path| path.ends_with("stat"))), (2, true));
        assert_eq!(by_number(&table.look(1, &[]), 40).usage.processor, 0.0);
        // Within four looks, nobody misses that it is back.
        run(&computer, 40, "firefox", 1, 0, 6000, 90_000);
        let seen: Vec<bool> =
            (0..4).map(|_| by_number(&table.look(1, &[]), 40).usage.processor > 0.0).collect();
        assert!(seen.contains(&true));
    }

    #[test]
    fn other_users_keep_their_secrets() {
        let computer = computer("users");
        let mut table = Table::new(computer.0.clone());
        table.tools.own = u32::MAX;
        let list = table.look(1, &[]);
        let firefox = by_number(&list, 40);
        assert!(!firefox.is_own && firefox.usage.read.is_none());
        assert_eq!((&*firefox.program.name, &firefox.origin), ("firefox", &Origin::Unknown));
        computer.link("run/systemd/dynamic-uid/direct:61184", "some-service");
        let names = [30_007, 61_184, 4711].map(|number| table.tools.users.name(number).to_string());
        assert_eq!(names, ["nixbld", "some-service", "4711"]);
    }

    #[test]
    fn this_process_is_there() {
        let list = Table::new(Tree::default()).look(1, &[]);
        let own = by_number(&list, std::process::id());
        assert!(own.is_own && own.usage.memory > 0 && own.program.name.starts_with("nix_manager"));
        assert_eq!(owner(own.id), Some(Some(unsafe { libc::getuid() })));
        assert_eq!(owner(Id { start: own.id.start + 1, ..own.id }), None);
    }
}
