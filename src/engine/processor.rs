//! The processor: how it is built, how busy, how fast and how warm it is.

use std::{collections::BTreeMap, path::PathBuf};

use super::{
    facts,
    kernel::{self, Tree},
};

/// Time that something worked, and all the time there was. Both only ever grow.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Times {
    busy: u64,
    all: u64,
}

impl Times {
    fn of(line: &str) -> Self {
        // User, nice, system, idle, waiting for a disk, two kinds of interrupts, and time taken by other computers.
        // What comes after that is counted in the first ones already.
        let times = line.split_ascii_whitespace().take(8).map(|text| text.parse::<u64>().unwrap_or(0));
        let (mut all, mut idle) = (0, 0);
        for (place, time) in times.enumerate() {
            all += time;
            idle += if matches!(place, 3 | 4) { time } else { 0 };
        }
        Self { busy: all - idle, all }
    }

    /// From 0 to 1.
    pub fn since(&self, before: &Self) -> f64 {
        let part = |now: u64, before: u64| now.saturating_sub(before) as f64;
        let all = part(self.all, before.all);
        if all > 0.0 { (part(self.busy, before.busy) / all).clamp(0.0, 1.0) } else { 0.0 }
    }
}

/// The whole processor, and every thread at the place that is its number. `stat` is `/proc/stat`.
fn times(stat: &str) -> (Times, Vec<Times>) {
    let (mut whole, mut threads) = (Times::default(), Vec::new());
    // The processor comes first. A long line about interrupts follows, which nobody has to look through.
    for line in stat.lines().map_while(|line| line.strip_prefix("cpu")) {
        let (number, rest) = line.split_once(' ').unwrap_or((line, ""));
        match number.parse::<usize>() {
            Ok(number) => {
                // Those that are switched off are left out.
                threads.resize(threads.len().max(number + 1), Times::default());
                threads[number] = Times::of(rest);
            }
            Err(_) => whole = Times::of(rest),
        }
    }
    (whole, threads)
}

/// Compares every look with the one before.
#[derive(Default)]
pub struct Meter {
    whole: Times,
    threads: Vec<Times>,
}

impl Meter {
    /// How busy the processor and every thread was since the last look, from 0 to 1. The first answer is the average
    /// since the start of the computer.
    pub fn look(&mut self, stat: &str) -> (f64, Vec<f64>) {
        let (whole, threads) = times(stat);
        let before = |number: usize| self.threads.get(number).copied().unwrap_or_default();
        let busy = threads.iter().enumerate().map(|(number, now)| now.since(&before(number))).collect();
        let answer = (whole.since(&self.whole), busy);
        *self = Self { whole, threads };
        answer
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// All there is.
    #[default]
    Whole,
    /// A piece of silicon of its own, with a sensor of its own.
    Chiplet,
    /// Cores that share a cache.
    Cluster,
    Fast,
    Small,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Core {
    /// What it can do at once, by the numbers of the kernel. Two are twins that share everything in the core.
    pub threads: Vec<usize>,
    /// The processor it is in and its number there, which has gaps.
    address: (usize, usize),
}

/// Cores that belong together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub kind: Kind,
    pub cores: Vec<Core>,
    /// Bytes of the third cache.
    pub cache: u64,
}

/// How the processor is built. Everything about single cores comes in the order that they have here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub parts: Vec<Part>,
}

const PROCESSORS: &str = "sys/devices/system/cpu";

impl Layout {
    /// `chiplets` is how many of them have a sensor.
    pub fn read(tree: &Tree, chiplets: usize) -> Self {
        // Processors of Intel with two kinds of cores have a counter for each kind.
        let kind = |name: &str| kernel::list(&tree.text(format!("sys/devices/{name}/cpus")));
        let (fast, small) = (kind("cpu_core"), kind("cpu_atom"));
        let is_mixed = !fast.is_empty() && !small.is_empty();
        let mut parts: BTreeMap<(usize, Option<usize>), Part> = BTreeMap::new();
        for thread in kernel::list(&tree.text(format!("{PROCESSORS}/online"))) {
            let folder = tree.at(format!("{PROCESSORS}/cpu{thread}"));
            let mut threads = kernel::list(&kernel::text(folder.join("topology/thread_siblings_list")));
            if threads.is_empty() {
                threads.push(thread);
            }
            if threads[0] != thread {
                // Its core is there already.
                continue;
            }
            let number = |name: &str| kernel::number(folder.join("topology").join(name)).unwrap_or(0);
            let core = Core { threads, address: (number("physical_package_id"), number("core_id")) };
            let cache = folder.join("cache/index3");
            let sharing = kernel::list(&kernel::text(cache.join("shared_cpu_list"))).first().copied();
            // The small cores of a mixed processor may have no third cache, and still belong together.
            let key = if is_mixed { (usize::from(!fast.contains(&thread)), None) } else { (0, sharing) };
            let part = parts.entry(key).or_default();
            part.cache = part.cache.max(size(&kernel::text(cache.join("size"))));
            part.cores.push(core);
        }
        let mut parts: Vec<Part> = parts.into_values().collect();
        parts.sort_by_key(|part| if is_mixed { 0 } else { part.cores[0].threads[0] });
        let speeds: Vec<u64> = parts.iter().map(|part| part.speed(tree)).collect();
        let fastest = speeds.iter().max().copied().unwrap_or(0);
        // Small differences are a matter of luck in the factory, and not of the kind of core.
        let is_slow = |speed: &u64| speed * 10 < fastest * 9;
        let has_slow = speeds.iter().any(is_slow);
        // The second generation of Ryzen has two caches on each chiplet. Two kinds of cores also have a cache each, but
        // these are not the same.
        let is_even = parts.len() == chiplets || !has_slow && parts.len().is_multiple_of(chiplets.max(1));
        let is_chiplets = !is_mixed && chiplets > 0 && parts.len() >= chiplets && is_even;
        if is_chiplets {
            parts = parts.chunks(parts.len() / chiplets).map(joined).collect();
        }
        let count = parts.len();
        for (place, part) in parts.iter_mut().enumerate() {
            part.kind = match place {
                _ if count == 1 => Kind::Whole,
                0 if is_mixed => Kind::Fast,
                _ if is_mixed => Kind::Small,
                _ if is_chiplets => Kind::Chiplet,
                _ if is_slow(&speeds[place]) => Kind::Small,
                _ if has_slow => Kind::Fast,
                _ => Kind::Cluster,
            };
        }
        Self { parts }
    }

    pub fn cores(&self) -> impl Iterator<Item = &Core> {
        self.parts.iter().flat_map(|part| &part.cores)
    }

    pub fn threads(&self) -> usize {
        self.cores().map(|core| core.threads.len()).sum()
    }
}

impl Part {
    fn speed(&self, tree: &Tree) -> u64 {
        let of = |core: &Core| kernel::number(clock_file(tree, core.threads[0], "cpuinfo_max_freq"));
        self.cores.iter().filter_map(of).max().unwrap_or(0)
    }
}

fn joined(parts: &[Part]) -> Part {
    Part {
        kind: Kind::default(),
        cores: parts.iter().flat_map(|part| part.cores.clone()).collect(),
        cache: parts.iter().map(|part| part.cache).sum(),
    }
}

fn clock_file(tree: &Tree, thread: usize, name: &str) -> PathBuf {
    tree.at(format!("{PROCESSORS}/cpu{thread}/cpufreq/{name}"))
}

/// "32768K"
fn size(text: &str) -> u64 {
    let text = text.trim();
    let (digits, unit) = text.split_at(text.trim_end_matches(char::is_alphabetic).len());
    digits.parse::<u64>().unwrap_or(0) * if unit == "M" { 1 << 20 } else { 1 << 10 }
}

/// A core that works less than this has no speed worth to know.
const AWAKE: f64 = 0.03;

/// How fast each core is right now, in hertz. Nothing for those that rest.
pub fn clocks(tree: &Tree, layout: &Layout, busy: &[f64]) -> Vec<Option<f64>> {
    let load = |thread: usize| busy.get(thread).copied().unwrap_or(0.0);
    let look = |thread: usize| kernel::number::<u64>(clock_file(tree, thread, "scaling_cur_freq"));
    // The clock is measured with every tick. Without one in the last fiftieth of a second, the same file has a fixed
    // value that means nothing, such as the lowest speed or the one on the box. A thread that rests tells which one
    // that is.
    let all = layout.cores().flat_map(|core| &core.threads).copied();
    let fixed = all.min_by(|&a, &b| load(a).total_cmp(&load(b))).filter(|&thread| load(thread) < AWAKE);
    let fixed = fixed.and_then(look);
    let of = |core: &Core| {
        let threads = core.threads.iter().copied();
        let busiest = threads.max_by(|&a, &b| load(a).total_cmp(&load(b)))?;
        let speed = if load(busiest) < AWAKE { None } else { look(busiest) };
        speed.filter(|_| speed != fixed).map(|kilohertz| kilohertz as f64 * 1000.0)
    };
    layout.cores().map(of).collect()
}

/// In degrees, as far as the processor tells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heat {
    pub whole: Option<f64>,
    /// One for each part. Only the chiplets of AMD have this.
    pub parts: Vec<Option<f64>>,
    /// One for each core. Only processors of Intel have this.
    pub cores: Vec<Option<f64>>,
}

/// Where the heat of the processor is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sensors {
    /// The hottest one counts, if there is more than one processor.
    whole: Vec<PathBuf>,
    chiplets: Vec<PathBuf>,
    /// By the address of the core.
    cores: BTreeMap<(usize, usize), PathBuf>,
    /// Where the processor slows itself down.
    limit: Option<f64>,
}

impl Sensors {
    /// Others would say something about a disk or a battery.
    pub fn find(tree: &Tree) -> Self {
        let mut found = Self::default();
        for folder in kernel::sensors(tree, &["coretemp", "k10temp", "zenpower", "cpu_thermal"]) {
            found.add(&folder);
        }
        // Some only have the short way that the kernel uses for its own decisions.
        if found.warmth().is_none() {
            let zones = kernel::folder(tree.at("sys/class/thermal")).into_iter();
            let is_wanted = |kind: String| matches!(&*kind, "x86_pkg_temp" | "cpu-thermal");
            let zone = zones.into_iter().find(|zone| kernel::word(zone.join("type")).is_some_and(is_wanted));
            found.whole.extend(zone.map(|zone| zone.join("temp")));
        }
        found
    }

    fn add(&mut self, folder: &PathBuf) {
        let labels = kernel::folder(folder).into_iter().filter_map(|path| {
            let number =
                kernel::file_name(&path).strip_prefix("temp")?.strip_suffix("_label")?.parse().ok()?;
            Some((number, kernel::word(&path)?))
        });
        let labels: BTreeMap<u32, String> = labels.collect();
        let input = |number: u32| folder.join(format!("temp{number}_input"));
        let numbered = |label: &str, name: &str| label.strip_prefix(name)?.parse::<usize>().ok();
        let package = labels.values().find_map(|label| numbered(label, "Package id ")).unwrap_or(0);
        for (&number, label) in &labels {
            if let Some(core) = numbered(label, "Core ") {
                self.cores.insert((package, core), input(number));
            } else if numbered(label, "Tccd").is_some() {
                self.chiplets.push(input(number));
            }
        }
        // Some models of AMD add up to 27 degrees to "Tctl", to make the fans faster. Those have the truth in "Tdie".
        let honest = labels.iter().find(|(_, label)| *label == "Tdie").map_or(1, |(&number, _)| number);
        self.whole.push(input(honest));
        self.limit = self.limit.or_else(|| kernel::degrees(folder.join("temp1_crit")));
    }

    /// Degrees at which it slows itself down.
    pub fn limit(&self) -> Option<f64> {
        self.limit
    }

    /// The one number for the whole processor.
    pub fn warmth(&self) -> Option<f64> {
        let hottest = |paths: &mut dyn Iterator<Item = &PathBuf>| {
            paths.filter_map(kernel::degrees).max_by(|a, b| a.total_cmp(b))
        };
        // Old ones only have a sensor in each core.
        hottest(&mut self.whole.iter()).or_else(|| hottest(&mut self.cores.values()))
    }

    pub fn chiplets(&self) -> usize {
        self.chiplets.len()
    }

    pub fn read(&self, layout: &Layout) -> Heat {
        let has_chiplets = layout.parts.len() == self.chiplets.len();
        let chiplets = self.chiplets.iter().filter(|_| has_chiplets);
        let core = |core: &Core| self.cores.get(&core.address).and_then(kernel::degrees);
        Heat {
            whole: self.warmth(),
            parts: chiplets.map(kernel::degrees).collect(),
            cores: if self.cores.is_empty() { Vec::new() } else { layout.cores().map(core).collect() },
        }
    }
}

/// What does not change while the computer runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub name: String,
    pub layout: Layout,
    /// What decides how fast it is, such as "amd-pstate-epp".
    pub driver: Option<String>,
    /// In hertz.
    pub base: Option<f64>,
    pub highest: Option<f64>,
    /// Degrees at which it slows itself down. AMD tells nobody.
    pub limit: Option<f64>,
    /// The cores that the processor itself calls its best, by their place in the layout. Empty if it has no favorites.
    pub best: Vec<usize>,
}

impl About {
    pub fn read(tree: &Tree, sensors: &Sensors) -> Self {
        let layout = Layout::read(tree, sensors.chiplets());
        let first = layout.cores().next().map_or(0, |core| core.threads[0]);
        let kilo = |name: &str| kernel::number::<f64>(clock_file(tree, first, name)).map(|kilo| kilo * 1e3);
        let nominal = || {
            let path = format!("{PROCESSORS}/cpu{first}/acpi_cppc/nominal_freq");
            // Many mainboards leave this empty.
            kernel::number::<f64>(tree.at(path)).filter(|&mega| mega > 0.0).map(|mega| mega * 1e6)
        };
        let speeds = layout.parts.iter().map(|part| part.speed(tree));
        Self {
            name: facts::processor(&tree.text("proc/cpuinfo")),
            driver: kernel::word(clock_file(tree, first, "scaling_driver")),
            base: kilo("base_frequency").or_else(nominal),
            highest: speeds.max().filter(|&kilo| kilo > 0).map(|kilo| kilo as f64 * 1e3),
            limit: sensors.limit,
            best: best(tree, &layout),
            layout,
        }
    }
}

fn best(tree: &Tree, layout: &Layout) -> Vec<usize> {
    let rank = |core: &Core| {
        let thread = core.threads[0];
        kernel::number::<u32>(clock_file(tree, thread, "amd_pstate_prefcore_ranking"))
            .or_else(|| kernel::number(tree.at(format!("{PROCESSORS}/cpu{thread}/acpi_cppc/highest_perf"))))
    };
    let ranks: Vec<Option<u32>> = layout.cores().map(rank).collect();
    let highest = ranks.iter().flatten().max();
    let best: Vec<usize> = (0..ranks.len())
        .filter(|&place| ranks[place].is_some() && ranks[place].as_ref() == highest)
        .collect();
    // If many are the best, they are only of another kind than the rest.
    if best.len() * 4 > ranks.len() { Vec::new() } else { best }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::engine::kernel::tests::Computer;

    /// Two chiplets with two cores each, and two threads on every core.
    pub fn ryzen(computer: &Computer) {
        computer.write(format!("{PROCESSORS}/online"), "0-7\n");
        for thread in 0..8 {
            let folder = format!("{PROCESSORS}/cpu{thread}");
            let (core, chiplet) = (thread % 4, thread % 4 / 2);
            let (first, last) = (chiplet * 2, chiplet * 2 + 1);
            computer.write_all(
                &folder,
                &[
                    ("topology/thread_siblings_list", &format!("{core},{}\n", core + 4)),
                    ("topology/core_id", &format!("{}\n", core % 2 + chiplet * 8)),
                    ("topology/physical_package_id", "0\n"),
                    ("cache/index3/shared_cpu_list", &format!("{first}-{last},{}-{}\n", first + 4, last + 4)),
                    ("cache/index3/size", "32768K\n"),
                    ("cpufreq/scaling_driver", "amd-pstate-epp\n"),
                    ("cpufreq/cpuinfo_max_freq", "5733000\n"),
                    ("cpufreq/amd_pstate_prefcore_ranking", ["236\n", "231\n", "226\n", "221\n"][core]),
                    ("cpufreq/scaling_cur_freq", "3000000\n"),
                    ("acpi_cppc/nominal_freq", "4700\n"),
                ],
            );
        }
        computer.write_all(
            "sys/class/hwmon/hwmon2",
            &[
                ("name", "k10temp\n"),
                ("temp1_input", "72500\n"),
                ("temp1_label", "Tctl\n"),
                ("temp3_input", "71000\n"),
                ("temp3_label", "Tccd1\n"),
                ("temp4_input", "58000\n"),
                ("temp4_label", "Tccd2\n"),
            ],
        );
        computer.write("sys/class/hwmon/hwmon1/name", "nvme\n");
        computer.write("sys/class/hwmon/hwmon1/temp1_input", "44000\n");
    }

    /// Two fast cores with two threads, two small ones with one.
    pub fn core(computer: &Computer) {
        computer.write(format!("{PROCESSORS}/online"), "0-5\n");
        computer.write("sys/devices/cpu_core/cpus", "0-3\n");
        computer.write("sys/devices/cpu_atom/cpus", "4-5\n");
        for thread in 0..6 {
            let folder = format!("{PROCESSORS}/cpu{thread}");
            let twins = ["0-1", "0-1", "2-3", "2-3", "4", "5"][thread];
            let (number, speed) =
                ([0, 0, 4, 4, 8, 9][thread], if thread < 4 { 4_700_000 } else { 3_500_000 });
            computer.write_all(
                &folder,
                &[
                    ("topology/thread_siblings_list", twins),
                    ("topology/core_id", &number.to_string()),
                    ("cache/index3/shared_cpu_list", "0-5\n"),
                    ("cache/index3/size", "24576K\n"),
                    ("cpufreq/cpuinfo_max_freq", &speed.to_string()),
                    ("cpufreq/base_frequency", "2300000\n"),
                    ("acpi_cppc/highest_perf", if thread < 4 { "65\n" } else { "43\n" }),
                ],
            );
        }
        let files = [("name", "coretemp"), ("temp1_label", "Package id 0"), ("temp1_input", "81000")];
        computer.write_all("sys/class/hwmon/hwmon4", &files);
        computer.write("sys/class/hwmon/hwmon4/temp1_crit", "100000\n");
        for (number, degrees) in [(0, 80_000), (4, 62_000), (8, 55_000)] {
            let file = |end: &str| format!("sys/class/hwmon/hwmon4/temp{}_{end}", number + 2);
            computer.write(file("label"), format!("Core {number}\n"));
            computer.write(file("input"), format!("{degrees}\n"));
        }
    }

    #[test]
    fn time_of_every_thread() {
        let stat =
            "cpu  10 1 5 80 4 0 1 2 7 0\ncpu0 4 1 5 40 0 0 0 0 7 0\ncpu2 6 0 0 40 4 0 1 2 0 0\nintr 5 1\n";
        let (whole, threads) = times(stat);
        assert_eq!(whole, Times { busy: 19, all: 103 });
        assert_eq!(threads[0], Times { busy: 10, all: 50 });
        // Number 1 is switched off.
        assert_eq!((threads[1], threads.len()), (Times::default(), 3));
        assert_eq!(times(""), (Times::default(), Vec::new()));
        let later = Times { busy: 44, all: 203 };
        assert_eq!(later.since(&whole), 0.25);
        // Time that waits for a disk sometimes runs backwards.
        assert_eq!(whole.since(&later), 0.0);

        let mut meter = Meter::default();
        assert_eq!(meter.look(stat), (19.0 / 103.0, vec![0.2, 0.0, 9.0 / 53.0]));
        let later =
            "cpu 60 1 5 130 4 0 1 2\ncpu0 54 1 5 40 0 0 0 0\ncpu1 1 0 0 1 0 0 0 0\ncpu2 6 0 0 90 4 0 1 2\n";
        assert_eq!(meter.look(later), (0.5, vec![1.0, 0.5, 0.0]));
    }

    #[test]
    fn a_desktop_with_two_chiplets() {
        let computer = Computer::new("ryzen");
        ryzen(&computer);
        let sensors = Sensors::find(&computer.0);
        let about = About::read(&computer.0, &sensors);
        let parts = &about.layout.parts;
        assert_eq!(
            parts.iter().map(|part| (part.kind, part.cache)).collect::<Vec<_>>(),
            [(Kind::Chiplet, 32 << 20), (Kind::Chiplet, 32 << 20)]
        );
        let threads = |part: &Part| part.cores.iter().map(|core| core.threads.clone()).collect::<Vec<_>>();
        assert_eq!(threads(&parts[0]), [[0, 4], [1, 5]]);
        assert_eq!(threads(&parts[1]), [[2, 6], [3, 7]]);
        assert_eq!((about.base, about.highest, about.limit), (Some(4.7e9), Some(5.733e9), None));
        assert_eq!((about.best.as_slice(), about.driver.as_deref()), (&[0][..], Some("amd-pstate-epp")));
        let heat = sensors.read(&about.layout);
        assert_eq!(heat.whole, Some(72.5));
        assert_eq!((heat.parts, heat.cores), (vec![Some(71.0), Some(58.0)], Vec::new()));
    }

    #[test]
    fn two_caches_on_one_chiplet() {
        let computer = Computer::new("ryzen-two");
        ryzen(&computer);
        computer.remove("sys/class/hwmon/hwmon2/temp4_label");
        let layout = Layout::read(&computer.0, Sensors::find(&computer.0).chiplets());
        assert_eq!(layout.parts.len(), 1);
        assert_eq!((layout.parts[0].kind, layout.parts[0].cache), (Kind::Whole, 64 << 20));
        assert_eq!((layout.cores().count(), layout.threads()), (4, 8));
        // Without any sensor nobody knows whether they are apart.
        let layout = Layout::read(&computer.0, 0);
        assert_eq!(layout.parts.iter().map(|part| part.kind).collect::<Vec<_>>(), [Kind::Cluster; 2]);
        // A small processor of the fifth generation has fast and small cores on one piece of silicon.
        for thread in [2, 3, 6, 7] {
            computer.write(format!("{PROCESSORS}/cpu{thread}/cpufreq/cpuinfo_max_freq"), "3300000\n");
        }
        let layout = Layout::read(&computer.0, 1);
        assert_eq!(layout.parts.iter().map(|part| part.kind).collect::<Vec<_>>(), [Kind::Fast, Kind::Small]);
    }

    #[test]
    fn a_laptop_with_two_kinds_of_cores() {
        let computer = Computer::new("core");
        core(&computer);
        let sensors = Sensors::find(&computer.0);
        let about = About::read(&computer.0, &sensors);
        let kinds: Vec<_> = about.layout.parts.iter().map(|part| (part.kind, part.cores.len())).collect();
        assert_eq!(kinds, [(Kind::Fast, 2), (Kind::Small, 2)]);
        assert_eq!((about.base, about.limit), (Some(2.3e9), Some(100.0)));
        assert!(about.best.is_empty());
        let heat = sensors.read(&about.layout);
        // The last core has no sensor of its own.
        assert_eq!(heat.cores, [Some(80.0), Some(62.0), Some(55.0), None]);
        assert_eq!((heat.whole, heat.parts), (Some(81.0), Vec::new()));
    }

    #[test]
    fn the_honest_sensor_wins() {
        let computer = Computer::new("tdie");
        let files = [("name", "k10temp"), ("temp1_label", "Tctl"), ("temp1_input", "70000")];
        computer.write_all("sys/class/hwmon/hwmon0", &files);
        computer.write_all("sys/class/hwmon/hwmon0", &[("temp2_label", "Tdie"), ("temp2_input", "50000")]);
        assert_eq!(Sensors::find(&computer.0).warmth(), Some(50.0));
        // Without a chip, the zone has to do.
        computer.remove("sys/class/hwmon");
        computer.write_all("sys/class/thermal/thermal_zone0", &[("type", "acpitz"), ("temp", "20000")]);
        computer.write_all("sys/class/thermal/thermal_zone1", &[("type", "x86_pkg_temp"), ("temp", "48000")]);
        assert_eq!(Sensors::find(&computer.0).warmth(), Some(48.0));
        computer.remove("sys/class/thermal");
        assert_eq!(Sensors::find(&computer.0).warmth(), None);
    }

    #[test]
    fn cores_that_rest_have_no_clock() {
        let computer = Computer::new("clocks");
        ryzen(&computer);
        let layout = Layout::read(&computer.0, 2);
        let clock = |thread: usize, kilohertz: &str| {
            computer.write(format!("{PROCESSORS}/cpu{thread}/cpufreq/scaling_cur_freq"), kilohertz);
        };
        // The second thread of the first core works, and the third core had no tick when somebody looked.
        clock(4, "5450123\n");
        clock(1, "4210007\n");
        let busy = [0.0, 0.4, 0.2, 0.01, 0.9, 0.0, 0.0, 0.0];
        assert_eq!(clocks(&computer.0, &layout, &busy), [Some(5.450_123e9), Some(4.210_007e9), None, None]);
        // With everything at work, nobody can say what the fixed value is.
        assert_eq!(clocks(&computer.0, &layout, &[1.0; 8]).len(), 4);
        assert_eq!(clocks(&Computer::new("nothing").0, &layout, &busy), [None; 4]);
    }

    #[test]
    fn a_computer_that_says_nothing() {
        let computer = Computer::new("silent");
        let about = About::read(&computer.0, &Sensors::find(&computer.0));
        assert_eq!(about, About::default());
        assert_eq!(size("96M\n"), 96 << 20);
        assert_eq!(size(""), 0);
    }
}
