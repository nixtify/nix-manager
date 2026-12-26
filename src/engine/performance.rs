//! Everything about what the computer does right now, for the page about performance. Nothing in here runs by itself:
//! without somebody who calls [`Monitor::look`], nothing is read. Nothing is written down either.
//!
//! With 500 processes, the first look takes about 25 ms of one core, and each one after that 4 ms. That was measured in
//! a virtual machine, with the test `cost` at the end. It has to stay below 5 ms.

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use super::{
    battery,
    gpu::{self, Card, Details, Load},
    groups::{self, Group},
    kernel::Tree,
    memory::{self, Memory, Module, Modules},
    origin::Origins,
    processes::Table,
    processor::{self, Heat, Meter, Sensors},
    traffic::{self, AboutDisk, AboutNetwork, Disk, Disks, Network, Networks},
};

/// What hardly changes, or takes long to answer, is asked again after this many looks.
const SELDOM: u64 = 10;
const SOMETIMES: u64 = 4;
/// Without a look for this long, the numbers are about something that is over.
const PAUSE: Duration = Duration::from_secs(4);

/// What the computer is made of.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub processor: processor::About,
    pub modules: Modules,
    /// What the memory has no room for is packed, and does not go to a disk.
    pub is_packed: bool,
    pub cards: Vec<gpu::About>,
    pub disks: Vec<AboutDisk>,
    pub networks: Vec<AboutNetwork>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Graphics {
    /// Nothing if it does not tell. Then there is still `own`.
    pub load: Option<Load>,
    pub details: Details,
    /// How busy it is with programs of the user, from 0 to 1.
    pub own: f64,
}

/// The part of the last ten seconds in which something had to wait, from 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pressure {
    pub processor: Option<f64>,
    pub memory: Option<f64>,
    pub disks: Option<f64>,
}

/// One look at everything. Lists about parts of the computer are in the same order as those in `about`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moment {
    /// If not, there was nothing to compare with: how busy something is means how busy it was since it started, or
    /// since the last look, and nothing has a speed yet.
    pub is_exact: bool,
    /// The same one until something changes.
    pub about: Arc<About>,
    /// How busy all of the processor and each of its threads is, from 0 to 1.
    pub processor: f64,
    pub threads: Vec<f64>,
    /// In hertz, for each core that works.
    pub clocks: Vec<Option<f64>>,
    pub heat: Heat,
    /// How many programs wanted to work at the same time, in the last minute, in five and in fifteen.
    pub load: Option<[f64; 3]>,
    pub pressure: Pressure,
    pub memory: Memory,
    pub module_heat: Vec<Option<f64>>,
    pub graphics: Vec<Graphics>,
    pub disks: Vec<Disk>,
    pub disk_heat: Vec<Option<f64>>,
    pub networks: Vec<Network>,
    /// The name of the one that is in use.
    pub main_network: Option<String>,
    /// Watts of the whole computer. Only a laptop without its cable knows.
    pub battery: Option<f64>,
    pub groups: Vec<Group>,
}

pub struct Monitor {
    tree: Tree,
    before: Option<Instant>,
    round: u64,
    meter: Meter,
    sensors: Sensors,
    disks: Disks,
    networks: Networks,
    batteries: Vec<PathBuf>,
    cards: Vec<Card>,
    table: Table,
    origins: Origins,
    /// What stays from the last look, with everything that is not read every time.
    last: Moment,
}

impl Default for Monitor {
    fn default() -> Self {
        Self::new(Tree::default())
    }
}

impl Monitor {
    fn new(tree: Tree) -> Self {
        Self {
            before: None,
            round: 0,
            meter: Meter::default(),
            sensors: Sensors::find(&tree),
            disks: Disks::new(tree.clone()),
            networks: Networks::new(tree.clone()),
            batteries: battery::find(&tree),
            cards: Card::all(&tree),
            table: Table::new(tree.clone()),
            origins: Origins::new(tree.clone()),
            last: Moment::default(),
            tree,
        }
    }

    /// Leaves out nothing in the next look, because something has just been done to a process.
    pub fn look_again(&mut self) {
        self.table.wake();
    }

    /// Watches the computer for this long, and says how it was. The first answer comes at once, and so does the one
    /// after a pause. This waits and reads, so it belongs into a thread of its own.
    pub fn look(&mut self, time: Duration) -> Moment {
        let before = self.before.filter(|before| before.elapsed() < time + PAUSE);
        let loads = gpu::watch(&mut self.cards, before.map_or_else(Instant::now, |before| before + time));
        let now = Instant::now();
        let seconds = self.before.map_or(1.0, |before| now.duration_since(before).as_secs_f64().max(0.001));
        self.before = Some(now);
        let is_time = |distance: u64| self.round.is_multiple_of(distance);
        let (is_seldom, is_sometimes) = (is_time(SELDOM), is_time(SOMETIMES));
        self.round += 1;

        let mut moment = Moment { is_exact: before.is_some(), ..std::mem::take(&mut self.last) };
        (moment.processor, moment.threads) = self.meter.look(&self.tree.text("proc/stat"));
        moment.memory = Memory::of(&self.tree.text("proc/meminfo")).unwrap_or_default();
        moment.disks = self.disks.look(seconds);
        moment.networks = self.networks.look(seconds);
        moment.load = load(&self.tree.text("proc/loadavg"));
        let pressure = |what: &str| pressure(&self.tree.text(format!("proc/pressure/{what}")));
        moment.pressure =
            Pressure { processor: pressure("cpu"), memory: pressure("memory"), disks: pressure("io") };

        if is_seldom || self.has_news(&moment) {
            let about = self.about(&moment);
            // Whoever has the old one can see that nothing is new.
            if *moment.about != about {
                moment.about = Arc::new(about);
            }
            moment.main_network = traffic::main_network(&self.tree, &moment.networks);
            moment.module_heat = moment.about.modules.list.iter().map(Module::heat).collect();
            moment.disk_heat = moment.about.disks.iter().map(AboutDisk::heat).collect();
        }
        if is_sometimes {
            moment.battery = battery::power(&self.batteries);
        }
        let layout = &moment.about.processor.layout;
        moment.heat = self.sensors.read(layout);
        // Without a last look, nobody knows which cores work right now.
        moment.clocks = if moment.is_exact {
            processor::clocks(&self.tree, layout, &moment.threads)
        } else {
            vec![None; layout.cores().count()]
        };

        // Numbers of threads can have gaps, so the longest list is not always right.
        let width = if layout.parts.is_empty() { moment.threads.len() } else { layout.threads() };
        let mut processes = self.table.look(width, &self.cards);
        self.origins.look(&mut processes);
        let own = self.table.work_on_cards();
        let cards = self.cards.iter_mut().zip(loads).zip(own);
        moment.graphics = cards
            .map(|((card, load), own)| Graphics { load, details: card.details(is_seldom), own })
            .collect();
        self.last = moment.clone();
        moment.groups = groups::groups(processes);
        moment
    }

    /// For when nobody looks any more: lets go of the graphics cards, so that they can sleep. The next look goes on
    /// from here.
    pub fn pause(&mut self) {
        self.cards.iter_mut().for_each(Card::close);
    }

    /// Whether there is another disk or network than before, or a card that was never awake until now.
    fn has_news(&self, moment: &Moment) -> bool {
        let about = &moment.about;
        !about.disks.iter().map(|disk| &disk.name).eq(moment.disks.iter().map(|disk| &disk.name))
            || !about.networks.iter().map(|one| &one.name).eq(moment.networks.iter().map(|one| &one.name))
            || self.cards.iter().any(Card::has_news)
    }

    fn about(&mut self, moment: &Moment) -> About {
        let old = &moment.about;
        let is_first = old.processor.layout.parts.is_empty();
        let (processor, modules) = if is_first {
            (processor::About::read(&self.tree, &self.sensors), Modules::read(&self.tree))
        } else {
            (old.processor.clone(), old.modules.clone())
        };
        let is_new = self.cards.len() != old.cards.len() || self.cards.iter().any(Card::has_news);
        let cards = if is_new { self.cards.iter_mut().map(Card::about).collect() } else { old.cards.clone() };
        let disks = moment.disks.iter().map(|disk| AboutDisk::read(&self.tree, &disk.name)).collect();
        let networks = moment.networks.iter().map(|one| AboutNetwork::read(&self.tree, &one.name)).collect();
        About { processor, modules, is_packed: memory::is_packed(&self.tree), cards, disks, networks }
    }
}

fn load(text: &str) -> Option<[f64; 3]> {
    let mut numbers = text.split(' ').map(|text| text.parse().ok());
    Some([numbers.next()??, numbers.next()??, numbers.next()??])
}

/// "some avg10=1.53 avg60=0.87 …"
fn pressure(text: &str) -> Option<f64> {
    let some = text.lines().find_map(|line| line.strip_prefix("some avg10="))?;
    some.split(' ').next()?.parse::<f64>().ok().map(|percent| percent / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{
        clients,
        gpu::tests::{Guard, is_harmless},
        kernel::tests::Computer,
        processes, vitals,
    };

    /// Shows what this finds out about a real computer: `cargo test --release show -- --ignored --nocapture`.
    #[test]
    #[ignore = "shows this computer"]
    fn show() {
        let mut monitor = Monitor::default();
        for time in [0, 1000, 1000] {
            let start = Instant::now();
            let mut moment = monitor.look(Duration::from_millis(time));
            let groups = std::mem::take(&mut moment.groups);
            eprintln!("{:?}\n{moment:#?}", start.elapsed());
            for group in groups {
                eprintln!(
                    "{} ({}) x{} {:.1} % {} MiB {:?} {:?} {:?}",
                    group.name,
                    group.user,
                    group.processes.len(),
                    group.usage.processor * 100.0,
                    group.usage.memory >> 20,
                    group.usage,
                    group.program.version(),
                    group.origin,
                );
            }
        }
    }

    const NOW: Duration = Duration::ZERO;

    #[test]
    fn a_desktop() {
        let computer = Computer::new("desktop");
        processor::tests::ryzen(&computer);
        gpu::tests::radeon(&computer, "card1");
        memory::tests::two_modules(&computer);
        traffic::tests::count(&computer, 0);
        processes::tests::run(&computer, 50, "zed", 1, 0, 100, 10);
        clients::tests::open(&computer, 50, &[(3, 1), (4, 1)], 0, 1024);
        computer.write("proc/uptime", "100.0 700.0\n");
        computer.write("proc/loadavg", "3.42 2.90 2.11 5/1200 4711\n");
        computer.write("proc/pressure/cpu", "some avg10=1.50 avg60=0.10 avg300=0.00 total=9\n");
        computer
            .write("proc/pressure/io", "some avg10=0.00 avg60=0.10 avg300=0.00 total=9\nfull avg10=9.00\n");
        computer.write("proc/meminfo", "MemTotal: 2000 kB\nMemFree: 100 kB\nMemAvailable: 500 kB\n");
        let stat = |busy: u64| {
            let lines = (0..8)
                .map(|number| format!("cpu{number} {} 0 0 100 0 0 0 0\n", busy * u64::from(number == 4)));
            computer.write("proc/stat", format!("cpu {busy} 0 0 800 0 0 0 0\n{}", lines.collect::<String>()));
        };
        stat(100);
        let mut monitor = Monitor::new(computer.0.clone());
        let first = monitor.look(Duration::from_secs(9));
        assert!(!first.is_exact && first.clocks == [None; 4]);

        stat(200);
        traffic::tests::count(&computer, 1 << 20);
        computer.write("sys/devices/system/cpu/cpu4/cpufreq/scaling_cur_freq", "5450000\n");
        let second = monitor.look(NOW);
        assert!(second.is_exact && Arc::ptr_eq(&first.about, &second.about));
        assert_eq!((second.processor, second.threads[4], second.threads[5]), (1.0, 1.0, 0.0));
        assert_eq!(second.clocks, [Some(5.45e9), None, None, None]);
        assert_eq!((second.heat.whole, second.heat.parts.len()), (Some(72.5), 2));
        assert_eq!(second.load, Some([3.42, 2.90, 2.11]));
        assert_eq!(second.pressure, Pressure { processor: Some(0.015), memory: None, disks: Some(0.0) });
        assert_eq!((second.memory.used, second.memory.cache), (1500 << 10, 400 << 10));
        assert_eq!((second.module_heat, second.battery), (vec![Some(45.0), Some(46.5)], None));
        assert!(second.disks[0].read > 0.0 && second.networks[0].received > 0.0);
        assert_eq!((second.disk_heat, second.main_network.as_deref()), (vec![Some(44.85)], Some("enp7s0")));
        assert_eq!(second.about.cards[0].memory, 17_163_091_968);
        let card = second.graphics[0];
        assert_eq!((card.load.unwrap().busy, card.details.power), (0.98, Some(263.0)));
        assert_eq!((second.groups.len(), &*second.groups[0].name), (1, "zed"));
        // Two files of the same user of the card.
        assert_eq!(second.groups[0].usage.video_memory, Some(1 << 20));

        // Another disk is a reason to look again.
        computer.write("sys/block/sda/device/model", "Old Disk\n");
        computer.write("proc/diskstats", "8 0 sda 1 0 8 1 1 0 8 1 0 1 1\n");
        assert_eq!(monitor.look(NOW).about.disks[0].model, "Old Disk");
    }

    #[test]
    fn a_laptop_whose_card_sleeps() {
        let computer = Computer::new("notebook");
        processor::tests::core(&computer);
        gpu::tests::laptop(&computer);
        processes::tests::run(&computer, 50, "zed", 1, 0, 100, 10);
        computer.link("proc/50/fd/3", "/dev/dri/renderD129");
        computer.write("proc/50/fdinfo/3", "drm-client-id:\t5\ndrm-engine-gfx:\t5 ns\n");
        computer.write("sys/class/drm/card1/device/drm/renderD129/dev", "226:129\n");
        let battery = [("type", "Battery\n"), ("status", "Discharging\n"), ("power_now", "6500000\n")];
        computer.write_all("sys/class/power_supply/BAT0", &battery);

        let guards = ["sys/class/drm/card1", "proc/50/fdinfo"].map(|path| Guard::new(&computer.0.at(path)));
        let mut monitor = Monitor::new(computer.0.clone());
        let looks: Vec<Moment> = (0..=2 * SELDOM).map(|_| monitor.look(NOW)).collect();
        let bad: Vec<_> = guards.iter().flat_map(Guard::opened).filter(|path| !is_harmless(path)).collect();
        assert!(bad.is_empty(), "{bad:?}");
        let last = looks.last().unwrap();
        // The one in use comes first.
        assert_eq!((last.graphics[0].load, last.graphics[0].details.clock), (None, Some(3.5e8)));
        assert!(last.graphics[1].load.unwrap().sleeps && last.graphics[1].details.slept.is_some());
        assert_eq!((last.battery, last.heat.cores.len()), (Some(6.5), 4));
    }

    #[test]
    fn a_computer_that_says_nothing() {
        let computer = Computer::new("empty");
        let mut monitor = Monitor::new(computer.0.clone());
        assert_eq!(monitor.look(NOW), Moment::default());
        assert_eq!(monitor.look(NOW), Moment { is_exact: true, ..Moment::default() });
        monitor.pause();
        // After a pause there is an answer at once.
        monitor.before = Instant::now().checked_sub(Duration::from_secs(60));
        let start = Instant::now();
        assert!(!monitor.look(Duration::from_secs(1)).is_exact && start.elapsed() < Duration::from_secs(1));
    }

    /// The processor time of this thread so far, in milliseconds. What the kernel does for it is in there as well.
    fn work() -> f64 {
        let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
        time.tv_sec as f64 * 1e3 + time.tv_nsec as f64 / 1e6
    }

    /// Something like a program with a window, for `cost`: 25 threads, 60 open files, and now and then a bit to do.
    #[test]
    #[ignore = "a part of `cost`"]
    fn crowd() {
        let Ok(kind) = std::env::var("NIX_MANAGER_CROWD") else { return };
        let _files: Vec<_> = (0..60).filter_map(|_| std::fs::File::open("/dev/null").ok()).collect();
        (0..23).for_each(|_| _ = std::thread::spawn(|| std::thread::sleep(Duration::from_secs(600))));
        loop {
            let start = work();
            while kind == "busy" && work() - start < 2.0 {}
            std::thread::sleep(Duration::from_millis(if kind == "busy" { 100 } else { 600_000 }));
        }
    }

    struct Crowd(Vec<std::process::Child>);

    impl Crowd {
        fn new() -> Self {
            use std::process::{Command, Stdio};
            let run =
                |command: &mut Command| command.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            let file = std::env::current_exe().unwrap();
            let window = |kind: &str| {
                let name = "engine::performance::tests::crowd";
                run(Command::new(&file).args(["--ignored", "--exact", name]).env("NIX_MANAGER_CROWD", kind))
            };
            let small = (0..340).map(|_| run(Command::new("sleep").arg("600")));
            let large = (0..60).map(|number| window(if number < 20 { "busy" } else { "quiet" }));
            Self(small.chain(large).collect())
        }
    }

    impl Drop for Crowd {
        fn drop(&mut self) {
            self.0.iter_mut().for_each(|child| _ = child.kill());
            self.0.iter_mut().for_each(|child| _ = child.wait());
        }
    }

    /// Measures what watching costs, next to 400 processes that this starts itself:
    /// `cargo test --release cost -- --ignored --nocapture`. The graphics card is made up, so its own part is missing.
    #[test]
    #[ignore = "takes a minute"]
    fn cost() {
        let _crowd = Crowd::new();
        std::thread::sleep(Duration::from_secs(3));
        let computer = Computer::new("cost");
        gpu::tests::radeon(&computer, "card1");
        let cards = Card::all(&computer.0);

        const LOOKS: u32 = 32;
        let measure = |what: &str, look: &mut dyn FnMut()| {
            let start = work();
            look();
            let first = work() - start;
            let start = work();
            (0..LOOKS).for_each(|_| look());
            let rest = (work() - start) / f64::from(LOOKS);
            eprintln!("{what}: first {first:.2} ms, then {rest:.2} ms, {:.2} % of a thread", rest / 10.0);
            rest
        };
        let second = || std::thread::sleep(Duration::from_secs(1));
        let mut watch = vitals::Watch::default();
        measure("the Overview", &mut || _ = watch.look(Duration::from_millis(250)));
        let mut table = Table::new(Tree::default());
        measure("processes and their graphics", &mut || {
            let processes = table.look(4, &cards);
            assert!(processes.len() > 400);
            second();
        });
        let mut monitor = Monitor { cards, ..Monitor::default() };
        let mut groups = Vec::new();
        let all = measure("everything", &mut || groups = monitor.look(Duration::from_secs(1)).groups);
        let count: usize = groups.iter().map(|group| group.processes.len()).sum();
        eprintln!("{count} processes in {} groups", groups.len());
        assert!(all < 5.0);
    }
}
