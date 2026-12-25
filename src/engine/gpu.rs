//! What the graphics cards do. AMD says so in files of the kernel, NVIDIA in a library that comes with its driver.
//! Cards of Intel tell only the administrator how busy they are, so of those there is little to see.
//!
//! Laptops switch a card off while nobody needs it. Nearly every question would wake it up and cost battery, so all of
//! them go through [`Card::look`] and [`Card::details`], which ask for its state first. That one question is harmless.

use std::{
    cmp::Reverse,
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use super::{
    facts,
    kernel::{self, Tree},
    nvml::Library,
};

/// A card with less memory of its own than this borrows from the computer, and that part counts as well.
const SMALL: u64 = 3 << 30;
/// A card only says what it does right now, so it is asked again and again, and the middle counts.
const AGAIN: Duration = Duration::from_millis(125);
/// A card that has nothing to do for this long may want to sleep.
const PATIENCE: Duration = Duration::from_secs(3);

/// One look at a card.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    /// From 0 to 1.
    pub busy: f64,
    /// Bytes in use, and all there are.
    pub memory: (u64, u64),
    pub temperature: Option<f64>,
    /// The card is switched off until something needs it.
    pub sleeps: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fan {
    /// In a minute.
    Turns(f64),
    /// Of its full speed, from 0 to 1.
    Part(f64),
}

/// Why a card is slower than it could be. At full load it is normal that power is the limit, but heat is not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub by_power: bool,
    pub by_current: bool,
    pub by_heat: bool,
}

/// How a card is connected: 4 and 16 for "PCIe 4.0 x16". While there is little to do, this is less than what it could
/// be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub generation: u8,
    pub lanes: u8,
}

/// Everything else about a card, as far as its driver tells. Clocks are in hertz, power in watts, heat in degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Details {
    pub clock: Option<f64>,
    pub memory_clock: Option<f64>,
    /// How busy the memory is, and the part that plays and records films. From 0 to 1.
    pub memory_busy: Option<f64>,
    pub video: Option<f64>,
    /// If the card is a part of the processor, this is the power of both.
    pub power: Option<f64>,
    pub power_limit: Option<f64>,
    pub fan: Option<Fan>,
    pub voltage: Option<f64>,
    pub hot_spot: Option<f64>,
    pub memory_heat: Option<f64>,
    /// Bytes that it borrows from the memory of the computer.
    pub borrowed: Option<u64>,
    pub link: Option<Link>,
    pub held: Option<Held>,
    /// How long it was switched off and on since the computer started.
    pub slept: Option<Duration>,
    pub worked: Option<Duration>,
}

/// Where a card has its ends: the highest clock, and the heat at which it slows down. Only known once it was awake.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    pub clock: Option<f64>,
    pub edge: Option<f64>,
    pub hot_spot: Option<f64>,
    pub memory: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vendor {
    Amd,
    Intel,
    Nvidia,
}

/// What does not change, apart from what a sleeping card keeps to itself.
#[derive(Clone, Debug, PartialEq)]
pub struct About {
    pub name: String,
    pub vendor: Vendor,
    /// Bytes. Nothing if it only borrows, or if it has not been awake yet.
    pub memory: u64,
    pub memory_maker: Option<String>,
    pub limits: Limits,
}

pub struct Card {
    /// Its folder below `/sys/class/drm`.
    place: PathBuf,
    kind: Kind,
    /// All of its memory. Only the library knows this for a card of NVIDIA, and only while it is awake.
    size: Option<u64>,
    /// It has little or no memory of its own and takes the rest from the computer, so that part counts as well.
    borrows: bool,
    limits: Option<Limits>,
    last: Option<Load>,
    details: Details,
    /// Since when it has nothing to do, and until when nobody asks it anything.
    idle: Option<Instant>,
    rest: Option<Instant>,
}

enum Kind {
    Amd {
        sensors: Option<PathBuf>,
    },
    /// The files with the clock of now and the highest one. Two drivers have different ones.
    Intel {
        clock: PathBuf,
        highest: PathBuf,
    },
    /// The library stays closed until the card is awake.
    Nvidia(Nvidia),
}

enum Nvidia {
    Closed,
    Open(Library),
    /// There is no library, or it does not know the card.
    Unknown,
}

impl Card {
    /// The largest card that says how busy it is. That is the one that games and models run on.
    pub fn find() -> Option<Self> {
        Self::find_in(&Tree::default())
    }

    pub fn find_in(tree: &Tree) -> Option<Self> {
        let can_tell = |card: &Self| match card.kind {
            Kind::Amd { .. } => true,
            Kind::Intel { .. } => false,
            Kind::Nvidia(_) => Library::is_there(),
        };
        Self::all(tree).into_iter().find(can_tell)
    }

    /// All cards, the one in use first.
    pub fn all(tree: &Tree) -> Vec<Self> {
        let places = kernel::folder(tree.at("sys/class/drm")).into_iter();
        // Next to "card1" there is also "card1-DP-1" for each socket of it.
        let is_card = |place: &PathBuf| {
            let number = kernel::file_name(place).strip_prefix("card");
            number.is_some_and(|number| number.parse::<u32>().is_ok())
        };
        let mut cards: Vec<Self> = places.filter(is_card).filter_map(Self::open).collect();
        // A card that is awake is the one in use.
        cards.sort_by_key(|card| Reverse((!card.sleeps(), card.size.unwrap_or(u64::MAX))));
        cards
    }

    fn open(place: PathBuf) -> Option<Self> {
        let folder = place.join("device");
        let kind = match kernel::word(folder.join("vendor"))?.as_str() {
            "0x1002" if folder.join("gpu_busy_percent").exists() => {
                Kind::Amd { sensors: kernel::folder(folder.join("hwmon")).into_iter().next() }
            }
            "0x8086" if place.join("gt_act_freq_mhz").exists() => {
                Kind::Intel { clock: place.join("gt_act_freq_mhz"), highest: place.join("gt_RP0_freq_mhz") }
            }
            "0x8086" => {
                let clocks = folder.join("tile0/gt0/freq0");
                Kind::Intel { clock: clocks.join("act_freq"), highest: clocks.join("rp0_freq") }
            }
            "0x10de" => Kind::Nvidia(Nvidia::Closed),
            _ => return None,
        };
        // Numbers that the driver remembers. The card is not asked for them.
        let memory =
            |kind: &str| kernel::number::<u64>(folder.join(format!("mem_info_{kind}_total"))).unwrap_or(0);
        let (borrows, size) = match kind {
            Kind::Amd { .. } if memory("vram") < SMALL => (true, Some(memory("vram") + memory("gtt"))),
            Kind::Amd { .. } => (false, Some(memory("vram"))),
            // Each of the two drivers has a file of its own that only cards with memory have.
            Kind::Intel { .. } => {
                let own = [place.join("lmem_total_bytes"), folder.join("tile0/vram0")];
                (!own.iter().any(|path| path.exists()), Some(0))
            }
            Kind::Nvidia(_) => (false, None),
        };
        let (limits, last, details, idle, rest) = (None, None, Details::default(), None, None);
        Some(Self { place, kind, size, borrows, limits, last, details, idle, rest })
    }

    /// The state is kept outside of the card, so this does not wake it up.
    pub fn sleeps(&self) -> bool {
        let state = kernel::word(self.folder().join("power/runtime_status"));
        matches!(state.as_deref(), Some("suspended" | "suspending"))
    }

    /// Whether nobody may ask it anything right now, because it sleeps or because it is about to.
    pub fn is_left_alone(&self) -> bool {
        self.sleeps() || self.rests(Instant::now())
    }

    fn rests(&self, now: Instant) -> bool {
        self.rest.is_some_and(|end| now < end)
    }

    fn folder(&self) -> PathBuf {
        self.place.join("device")
    }

    /// Whether it could switch itself off. One with a monitor never does.
    fn can_sleep(&self) -> bool {
        let name = kernel::file_name(&self.place);
        let is_socket = |path: &PathBuf| {
            kernel::file_name(path).strip_prefix(name).is_some_and(|rest| rest.starts_with('-'))
        };
        let has_monitor = |path: PathBuf| kernel::word(path.join("status")).as_deref() == Some("connected");
        kernel::word(self.folder().join("power/control")).as_deref() == Some("auto")
            && !kernel::folder(&self.place).into_iter().filter(is_socket).any(has_monitor)
    }

    /// How long it has to be left alone to fall asleep. Every answer starts this time anew.
    fn rest_time(&self) -> Duration {
        let delay = kernel::number(self.folder().join("power/autosuspend_delay_ms")).unwrap_or(5000);
        Duration::from_millis(delay).min(Duration::from_secs(30)) + Duration::from_secs(2)
    }

    /// How busy it is. Nothing if it does not tell.
    pub fn look(&mut self) -> Option<Load> {
        self.look_at(Instant::now())
    }

    fn look_at(&mut self, now: Instant) -> Option<Load> {
        if self.sleeps() {
            self.close();
            (self.idle, self.rest, self.details) = (None, None, Details::default());
            let memory = (0, self.size.unwrap_or(0));
            self.last = Some(Load { memory, sleeps: true, ..Load::default() });
            return self.last;
        }
        // Watching it would keep it awake for ever, because each answer counts as something to do.
        if self.rests(now) {
            return self.last;
        }
        self.last = self.ask();
        let has_work = match (&self.kind, self.last) {
            (_, Some(load)) => load.busy > 0.0,
            // Without any work the clock stands still.
            (Kind::Intel { clock, .. }, None) => kernel::number::<u32>(clock) != Some(0),
            _ => true,
        };
        self.idle = if has_work { None } else { self.idle.or(Some(now)) };
        let is_done = self.idle.is_some_and(|since| now.duration_since(since) >= PATIENCE);
        self.rest = (is_done && self.can_sleep()).then(|| now + self.rest_time());
        if self.rest.is_some() {
            self.close();
        }
        self.last
    }

    /// Only how busy it is, for all the looks in between.
    fn glance(&mut self) -> Option<f64> {
        if self.is_left_alone() {
            return None;
        }
        let busy = match &self.kind {
            Kind::Amd { .. } => self.percent("gpu_busy_percent"),
            Kind::Nvidia(Nvidia::Open(library)) => library.busy(),
            _ => None,
        }?;
        if busy > 0.0 {
            self.idle = None;
        }
        Some(busy)
    }

    /// Lets go of the library, which would keep the card awake.
    pub fn close(&mut self) {
        if let Kind::Nvidia(library @ Nvidia::Open(_)) = &mut self.kind {
            *library = Nvidia::Closed;
        }
    }

    fn ask(&mut self) -> Option<Load> {
        match &mut self.kind {
            Kind::Amd { sensors } => {
                let temperature = sensors.as_ref().map(|folder| folder.join("temp1_input"));
                let used = |kind: &str| self.number(&format!("mem_info_{kind}_used")).unwrap_or(0);
                // A part of a processor has a small piece for itself, which is always nearly full.
                let used = used("vram") + if self.borrows { used("gtt") } else { 0 };
                Some(Load {
                    busy: self.percent("gpu_busy_percent")?,
                    memory: (used, self.size.unwrap_or(0)),
                    temperature: temperature.and_then(kernel::degrees),
                    sleeps: false,
                })
            }
            Kind::Intel { .. } => None,
            Kind::Nvidia(library) => {
                if let Nvidia::Closed = library {
                    let address = fs::canonicalize(self.place.join("device")).unwrap_or_default();
                    *library =
                        Library::open(kernel::file_name(&address)).map_or(Nvidia::Unknown, Nvidia::Open);
                }
                let Nvidia::Open(library) = library else { return None };
                let load = library.look()?;
                self.size = Some(load.memory.1);
                Some(load)
            }
        }
    }

    /// Everything else. This belongs after [`Card::look`]. Some of it hardly ever changes, and is only asked again if
    /// this is thorough.
    pub fn details(&mut self, is_thorough: bool) -> Details {
        if self.is_left_alone() {
            let time = |file: &str| {
                kernel::number(self.folder().join("power").join(file)).map(Duration::from_millis)
            };
            return Details {
                slept: time("runtime_suspended_time"),
                worked: time("runtime_active_time"),
                ..self.details
            };
        }
        let before = self.details;
        // One that has just woken up has not told anything yet.
        let is_thorough = is_thorough || before == Details::default();
        self.details = match &self.kind {
            Kind::Amd { sensors } => self.details_of_amd(sensors.as_deref(), is_thorough),
            Kind::Intel { clock, .. } => {
                Details { clock: kernel::number::<f64>(clock).map(|mega| mega * 1e6), ..Details::default() }
            }
            Kind::Nvidia(Nvidia::Open(library)) => library.details(),
            Kind::Nvidia(_) => Details::default(),
        };
        self.details.link = if is_thorough { self.link() } else { before.link };
        self.details
    }

    fn details_of_amd(&self, sensors: Option<&Path>, is_thorough: bool) -> Details {
        let sensor = |file: &str| kernel::number::<f64>(sensors?.join(file));
        let micro = |file: &str| sensor(file).map(|number| number / 1e6).filter(|&watts| watts > 0.0);
        let degrees = |file: &str| kernel::degrees(sensors?.join(file));
        let is_busy = self.last.is_some_and(|load| load.busy > 0.5);
        Details {
            clock: sensor("freq1_input"),
            memory_clock: sensor("freq2_input"),
            memory_busy: self.percent("mem_busy_percent"),
            video: self.percent("vcn_busy_percent"),
            // Newer cards only have the second one.
            power: micro("power1_average").or_else(|| micro("power1_input")),
            power_limit: if is_thorough { micro("power1_cap") } else { self.details.power_limit },
            fan: sensor("fan1_input").map(Fan::Turns),
            voltage: sensor("in0_input").map(|milli| milli / 1000.0),
            hot_spot: degrees("temp2_input"),
            memory_heat: degrees("temp3_input"),
            borrowed: self.number("mem_info_gtt_used"),
            // A card with little to do is not held back by anything.
            held: is_busy.then(|| fs::read(self.folder().join("gpu_metrics")).ok()).flatten().and_then(held),
            ..Details::default()
        }
    }

    /// The connection to the mainboard. Cards of AMD have a switch of their own on them, and the way from there to the
    /// chip is always at its best. What counts is the outer end of that switch.
    fn link(&self) -> Option<Link> {
        let mut folder = fs::canonicalize(self.folder()).ok()?;
        while let Some(above) = folder.parent()
            && matches!(self.kind, Kind::Amd { .. })
            && kernel::word(above.join("vendor")).as_deref() == Some("0x1002")
            // A bridge, and not a part of the processor that has other work.
            && kernel::word(above.join("class")).is_some_and(|class| class.starts_with("0x0604"))
            && above.join("current_link_speed").exists()
        {
            folder = above.into();
        }
        let speed = kernel::word(folder.join("current_link_speed"))?;
        let generation = match speed.split(' ').next()? {
            "2.5" => 1,
            "5.0" => 2,
            "8.0" => 3,
            "16.0" => 4,
            "32.0" => 5,
            "64.0" => 6,
            _ => return None,
        };
        let lanes = kernel::number(folder.join("current_link_width")).filter(|&lanes| lanes > 0)?;
        Some(Link { generation, lanes })
    }

    /// May start a program to find the name, so this is only for the first time and for when a card woke up.
    pub fn about(&mut self) -> About {
        let limits = self.limits();
        About {
            name: facts::card_name(&self.folder()).unwrap_or_default(),
            vendor: match self.kind {
                Kind::Amd { .. } => Vendor::Amd,
                Kind::Intel { .. } => Vendor::Intel,
                Kind::Nvidia(_) => Vendor::Nvidia,
            },
            memory: self.size.unwrap_or(0),
            memory_maker: kernel::word(self.folder().join("mem_info_vram_vendor"))
                .filter(|name| name != "unknown"),
            limits,
        }
    }

    /// Asks for them once, as soon as the card is awake.
    pub fn limits(&mut self) -> Limits {
        if self.limits.is_none() && !self.is_left_alone() {
            self.limits = self.read_limits();
        }
        self.limits.unwrap_or_default()
    }

    /// Whether [`Card::about`] would say more than the last time.
    pub fn has_news(&self) -> bool {
        self.limits.is_none() && self.last.is_none_or(|load| !load.sleeps) && !self.is_left_alone()
    }

    fn read_limits(&self) -> Option<Limits> {
        match &self.kind {
            Kind::Amd { sensors } => {
                let degrees = |file: &str| kernel::degrees(sensors.as_ref()?.join(file));
                // "2: 2430Mhz *", one line for each step.
                let steps = kernel::text(self.folder().join("pp_dpm_sclk"));
                let step = |line: &str| {
                    let number = line.split_once(": ")?.1.trim_end_matches([' ', '*']);
                    number.to_lowercase().strip_suffix("mhz")?.parse::<f64>().ok()
                };
                Some(Limits {
                    clock: steps.lines().filter_map(step).reduce(f64::max).map(|mega| mega * 1e6),
                    edge: degrees("temp1_crit"),
                    hot_spot: degrees("temp2_crit"),
                    memory: degrees("temp3_crit"),
                })
            }
            Kind::Intel { highest, .. } => Some(Limits {
                clock: kernel::number::<f64>(highest).map(|mega| mega * 1e6),
                ..Limits::default()
            }),
            Kind::Nvidia(Nvidia::Open(library)) => Some(library.limits()),
            Kind::Nvidia(Nvidia::Closed) => None,
            Kind::Nvidia(Nvidia::Unknown) => Some(Limits::default()),
        }
    }

    /// Its files in `/dev/dri`, such as "card1" and "renderD128". Programs open these to use it.
    pub fn nodes(&self) -> Vec<String> {
        let nodes = kernel::folder(self.folder().join("drm"));
        nodes.iter().map(|path| kernel::file_name(path).to_string()).collect()
    }

    /// Whether what it takes from the memory of the computer counts as its own.
    pub fn borrows(&self) -> bool {
        self.borrows
    }

    fn number(&self, file: &str) -> Option<u64> {
        kernel::number(self.folder().join(file))
    }

    fn percent(&self, file: &str) -> Option<f64> {
        self.number(file).map(|percent| (percent as f64 / 100.0).clamp(0.0, 1.0))
    }
}

/// Keeps an eye on all of them until then, and says for each how busy it was on average.
pub fn watch(cards: &mut [Card], end: Instant) -> Vec<Option<Load>> {
    let mut seen = vec![(0.0, 1.0); cards.len()];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let mut has_answer = false;
        for (card, (sum, count)) in cards.iter_mut().zip(&mut seen) {
            if let Some(busy) = card.glance() {
                *sum += busy;
                *count += 1.0;
                has_answer = true;
            }
        }
        // While all of them sleep, so can this.
        thread::sleep(if has_answer { left.min(AGAIN) } else { left });
    }
    let last = |(card, (sum, count)): (&mut Card, (f64, f64))| {
        card.look().map(|load| Load { busy: (sum + load.busy) / count, ..load })
    };
    cards.iter_mut().zip(seen).map(last).collect()
}

/// Looks into the table of the driver that has everything in it. Most of it differs from card to card, but some
/// versions of the table have these reasons in a form that is the same for all.
fn held(table: Vec<u8>) -> Option<Held> {
    let place = match (table.get(2)?, table.get(3)?) {
        (1, 3) => 112,
        (2, 2..=4) => 120,
        _ => return None,
    };
    let bits = u64::from_le_bytes(table.get(place..place + 8)?.try_into().ok()?);
    let is = |first: u32, last: u32| (first..=last).any(|bit| bits >> bit & 1 == 1);
    // What a card cannot say is filled with ones.
    (bits != u64::MAX).then(|| Held { by_power: is(0, 15), by_current: is(16, 31), by_heat: is(32, 55) })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::engine::kernel::tests::Computer;

    const CARDS: &str = "sys/class/drm";

    fn card(computer: &Computer, name: &str, files: &[(&str, &str)]) {
        computer.write_all(&format!("{CARDS}/{name}/device"), files);
    }

    /// One with 16 GiB, on a monitor.
    pub fn radeon(computer: &Computer, name: &str) {
        let files = [
            ("vendor", "0x1002\n"),
            ("gpu_busy_percent", "98\n"),
            ("mem_busy_percent", "40\n"),
            ("vcn_busy_percent", "0\n"),
            ("mem_info_vram_used", "2000000000\n"),
            ("mem_info_vram_total", "17163091968\n"),
            ("mem_info_vram_vendor", "samsung\n"),
            ("mem_info_gtt_used", "5\n"),
            ("mem_info_gtt_total", "33000000000\n"),
            ("pp_dpm_sclk", "0: 500Mhz \n1: 2430Mhz *\n2: 2615Mhz \n"),
            ("current_link_speed", "16.0 GT/s PCIe\n"),
            ("current_link_width", "16\n"),
            ("power/runtime_status", "active\n"),
            ("power/control", "auto\n"),
            ("power/autosuspend_delay_ms", "5000\n"),
            ("power/runtime_active_time", "60000\n"),
            ("power/runtime_suspended_time", "3600000\n"),
            ("drm/renderD128/dev", "226:128\n"),
            (&format!("drm/{name}/dev"), "226:1\n"),
        ];
        card(computer, name, &files);
        let sensors = [
            ("name", "amdgpu\n"),
            ("temp1_input", "61000\n"),
            ("temp1_crit", "100000\n"),
            ("temp2_input", "78000\n"),
            ("temp2_crit", "110000\n"),
            ("temp3_input", "84000\n"),
            ("temp3_crit", "108000\n"),
            ("power1_average", "263000000\n"),
            ("power1_cap", "263000000\n"),
            ("fan1_input", "1430\n"),
            ("freq1_input", "2430000000\n"),
            ("freq2_input", "1249000000\n"),
            ("in0_input", "1081\n"),
        ];
        computer.write_all(&format!("{CARDS}/{name}/device/hwmon/hwmon3"), &sensors);
        computer.write(format!("{CARDS}/{name}/{name}-DP-1/status"), "connected\n");
    }

    /// A processor of Intel with its own graphics, and a card of NVIDIA that is switched off.
    pub fn laptop(computer: &Computer) {
        card(computer, "card0", &[("vendor", "0x8086\n"), ("power/runtime_status", "active\n")]);
        let clocks = [("gt_act_freq_mhz", "350\n"), ("gt_RP0_freq_mhz", "1450\n")];
        computer.write_all(&format!("{CARDS}/card0"), &clocks);
        let files = [
            ("vendor", "0x10de\n"),
            ("current_link_speed", "2.5 GT/s PCIe\n"),
            ("current_link_width", "8\n"),
            ("power/runtime_status", "suspended\n"),
            ("power/control", "auto\n"),
            ("power/runtime_active_time", "240000\n"),
            ("power/runtime_suspended_time", "7200000\n"),
        ];
        card(computer, "card1", &files);
        computer.write(format!("{CARDS}/card1/card1-HDMI-A-1/status"), "disconnected\n");
    }

    /// Notices every file that somebody opens below a folder.
    pub struct Guard {
        inotify: i32,
        folders: std::collections::HashMap<i32, PathBuf>,
    }

    impl Guard {
        pub fn new(folder: &Path) -> Self {
            let inotify = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
            assert!(inotify >= 0);
            let mut guard = Self { inotify, folders: Default::default() };
            guard.add(folder);
            guard
        }

        fn add(&mut self, folder: &Path) {
            let name = std::ffi::CString::new(folder.to_str().unwrap()).unwrap();
            let number = unsafe { libc::inotify_add_watch(self.inotify, name.as_ptr(), libc::IN_OPEN) };
            assert!(number >= 0);
            self.folders.insert(number, folder.into());
            for path in kernel::folder(folder) {
                if path.is_dir() {
                    self.add(&path);
                }
            }
        }

        /// Everything since the last time, without the folders themselves.
        pub fn opened(&self) -> Vec<PathBuf> {
            let mut events = vec![0u8; 1 << 16];
            let mut found = Vec::new();
            loop {
                let length = unsafe { libc::read(self.inotify, events.as_mut_ptr().cast(), events.len()) };
                if length <= 0 {
                    return found;
                }
                let mut rest = &events[..length as usize];
                while rest.len() >= 16 {
                    let number = |at: usize| u32::from_ne_bytes(rest[at..at + 4].try_into().unwrap());
                    let (folder, mask, size) = (number(0) as i32, number(4), number(12) as usize);
                    assert_eq!(mask & libc::IN_Q_OVERFLOW, 0);
                    let name = String::from_utf8_lossy(&rest[16..16 + size]);
                    if mask & libc::IN_ISDIR == 0 {
                        found.push(self.folders[&folder].join(name.trim_end_matches('\0')));
                    }
                    rest = &rest[16 + size..];
                }
            }
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe { libc::close(self.inotify) };
        }
    }

    /// What the kernel knows without the card: its state, its number, and what the driver wrote down.
    pub fn is_harmless(path: &Path) -> bool {
        let name = kernel::file_name(path);
        path.parent().is_some_and(|folder| folder.ends_with("power"))
            || matches!(name, "vendor" | "modalias" | "name" | "status")
            || name.starts_with("mem_info_")
    }

    #[test]
    fn the_largest_card_counts() {
        let computer = Computer::new("cards");
        card(&computer, "card0", &[("vendor", "0x8086\n")]);
        assert!(Card::find_in(&computer.0).is_none());

        // A part of a processor, which borrows its memory.
        let small = [
            ("vendor", "0x1002\n"),
            ("gpu_busy_percent", "7\n"),
            ("mem_info_vram_used", "400000000\n"),
            ("mem_info_vram_total", "536870912\n"),
            ("mem_info_gtt_used", "100000000\n"),
            ("mem_info_gtt_total", "8000000000\n"),
        ];
        card(&computer, "card1", &small);
        let mut found = Card::find_in(&computer.0).unwrap();
        let load = found.look().unwrap();
        assert_eq!((load.busy, load.memory), (0.07, (500_000_000, 8_536_870_912)));
        assert!(load.temperature.is_none() && found.borrows());

        // A real one next to it. What it could borrow does not count.
        radeon(&computer, "card2");
        let mut found = Card::find_in(&computer.0).unwrap();
        let load = found.look().unwrap();
        assert_eq!((load.busy, load.memory), (0.98, (2_000_000_000, 17_163_091_968)));
        assert!(load.temperature == Some(61.0) && !found.borrows());

        // Asleep, it is not asked.
        card(&computer, "card2", &[("power/runtime_status", "suspended\n")]);
        let sleeping = Load { memory: (0, 17_163_091_968), sleeps: true, ..Load::default() };
        assert_eq!(found.look(), Some(sleeping));
        assert_eq!(Card::find_in(&computer.0).unwrap().look().unwrap().busy, 0.07);
        let vendors: Vec<_> = Card::all(&computer.0).iter_mut().map(|card| card.about().vendor).collect();
        assert_eq!(vendors, [Vendor::Amd, Vendor::Intel, Vendor::Amd]);
    }

    #[test]
    fn everything_about_a_card() {
        let computer = Computer::new("details");
        radeon(&computer, "card1");
        let mut card = Card::all(&computer.0).remove(0);
        card.look();
        assert!(card.has_news());
        let about = card.about();
        assert_eq!((about.memory, about.memory_maker.as_deref()), (17_163_091_968, Some("samsung")));
        let limits =
            Limits { clock: Some(2.615e9), edge: Some(100.0), hot_spot: Some(110.0), memory: Some(108.0) };
        assert!(about.limits == limits && !card.has_news());
        assert_eq!(card.nodes(), ["card1", "renderD128"]);

        let mut table = vec![0; 120];
        table[..4].copy_from_slice(&[120, 0, 1, 3]);
        table[112..].copy_from_slice(&(1u64 << 1 | 1 << 33).to_le_bytes());
        computer.write(format!("{CARDS}/card1/device/gpu_metrics"), table);
        let details = card.details(true);
        let wanted = Details {
            clock: Some(2.43e9),
            memory_clock: Some(1.249e9),
            memory_busy: Some(0.4),
            video: Some(0.0),
            power: Some(263.0),
            power_limit: Some(263.0),
            fan: Some(Fan::Turns(1430.0)),
            voltage: Some(1.081),
            hot_spot: Some(78.0),
            memory_heat: Some(84.0),
            borrowed: Some(5),
            link: Some(Link { generation: 4, lanes: 16 }),
            held: Some(Held { by_power: true, by_current: false, by_heat: true }),
            slept: None,
            worked: None,
        };
        assert_eq!(details, wanted);
        // What hardly ever changes stays as it was.
        computer.remove(&format!("{CARDS}/card1/device/current_link_speed"));
        computer.remove(&format!("{CARDS}/card1/device/hwmon/hwmon3/power1_cap"));
        assert_eq!(card.details(false), wanted);
        let less = Details { link: None, power_limit: None, ..wanted };
        assert_eq!(card.details(true), less);
        // An empty table and one that is cut off say nothing.
        assert_eq!((held(vec![]), held(vec![120, 0, 1, 3, 0])), (None, None));
        let mut unknown = vec![0xff; 168];
        unknown[2..4].copy_from_slice(&[2, 4]);
        assert_eq!(held(unknown), None);
    }

    #[test]
    fn a_sleeping_card_is_left_alone() {
        let computer = Computer::new("asleep");
        laptop(&computer);
        radeon(&computer, "card2");
        card(&computer, "card2", &[("power/runtime_status", "suspended\n")]);
        let guards: Vec<Guard> =
            ["card1", "card2"].map(|name| Guard::new(&computer.0.at(format!("{CARDS}/{name}")))).into();
        let mut cards = Card::all(&computer.0);
        assert_eq!(cards.len(), 3);
        for _ in 0..3 {
            watch(&mut cards, Instant::now() + Duration::from_millis(1));
            for card in &mut cards {
                assert!(card.is_left_alone() || card.about().vendor == Vendor::Intel);
                card.about();
                card.details(true);
            }
        }
        let opened: Vec<PathBuf> = guards.iter().flat_map(Guard::opened).collect();
        assert!(opened.iter().any(|path| path.ends_with("power/runtime_status")));
        let bad: Vec<_> = opened.iter().filter(|path| !is_harmless(path)).collect();
        assert!(bad.is_empty(), "{bad:?}");

        let is_nvidia = |card: &&mut Card| matches!(card.kind, Kind::Nvidia(_));
        let nvidia = cards.iter_mut().find(is_nvidia).unwrap();
        assert_eq!(nvidia.look(), Some(Load { sleeps: true, ..Load::default() }));
        let details = nvidia.details(true);
        let hours = |hours: u64| Some(Duration::from_secs(hours * 3600));
        assert_eq!((details.slept, details.worked), (hours(2), Some(Duration::from_secs(240))));
        assert_eq!((details.clock, details.link), (None, None));
    }

    #[test]
    fn a_card_with_nothing_to_do_may_fall_asleep() {
        let computer = Computer::new("idle");
        radeon(&computer, "card1");
        let mut one = Card::all(&computer.0).remove(0);
        card(&computer, "card1", &[("gpu_busy_percent", "0\n")]);
        let start = Instant::now();
        let after = |seconds: u64| start + Duration::from_secs(seconds);
        // One with a monitor never sleeps, so it is asked every time.
        for second in 0..10 {
            one.look_at(after(second));
            assert!(!one.rests(after(second)));
        }
        computer.write(format!("{CARDS}/card1/card1-DP-1/status"), "disconnected\n");
        let guard = Guard::new(&computer.0.at(CARDS));
        one.look_at(after(10));
        assert!(one.rests(after(16)) && !one.rests(after(17)));
        guard.opened();
        assert_eq!(one.look_at(after(16)).map(|load| load.busy), Some(0.0));
        assert!(guard.opened().iter().all(|path| is_harmless(path)));
        // If it is still awake then, somebody else needs it. One look tells whether it has work again.
        one.look_at(after(17));
        assert!(one.rests(after(23)));
        card(&computer, "card1", &[("gpu_busy_percent", "50\n")]);
        assert_eq!(one.look_at(after(24)).map(|load| load.busy), Some(0.5));
        assert!(!one.rests(after(24)));
    }

    #[test]
    fn cards_of_intel_have_a_clock() {
        let computer = Computer::new("intel");
        laptop(&computer);
        let mut card = Card::all(&computer.0).into_iter().find(|card| !card.sleeps()).unwrap();
        assert_eq!((card.look(), card.borrows()), (None, true));
        assert_eq!(card.details(false).clock, Some(3.5e8));
        assert_eq!(card.about().limits.clock, Some(1.45e9));
    }

    #[test]
    fn the_connection_is_the_one_to_the_mainboard() {
        let computer = Computer::new("bridge");
        radeon(&computer, "card1");
        let devices = "sys/devices/pci0000:00";
        let bridge = |path: &str, vendor: &str, speed: &str| {
            let files = [
                ("vendor", vendor),
                ("class", "0x060400"),
                ("current_link_speed", speed),
                ("current_link_width", "16"),
            ];
            computer.write_all(&format!("{devices}/{path}"), &files);
        };
        bridge("0000:00:01.0", "0x1022", "2.5 GT/s PCIe");
        bridge("0000:00:01.0/0000:01:00.0", "0x1002", "8.0 GT/s PCIe");
        bridge("0000:00:01.0/0000:01:00.0/0000:02:00.0", "0x1002", "16.0 GT/s PCIe");
        let own = "0000:00:01.0/0000:01:00.0/0000:02:00.0/0000:03:00.0";
        fs::rename(computer.0.at(format!("{CARDS}/card1/device")), computer.0.at(format!("{devices}/{own}")))
            .unwrap();
        computer.link(&format!("{CARDS}/card1/device"), &format!("../../../../{devices}/{own}"));
        let mut card = Card::all(&computer.0).remove(0);
        card.look();
        assert_eq!(card.details(true).link, Some(Link { generation: 3, lanes: 16 }));
    }

    #[test]
    fn a_computer_without_cards() {
        let computer = Computer::new("no-cards");
        assert!(Card::all(&computer.0).is_empty());
        let start = Instant::now();
        assert!(watch(&mut [], start + Duration::from_millis(30)).is_empty());
        assert!(start.elapsed() >= Duration::from_millis(30));
    }
}
