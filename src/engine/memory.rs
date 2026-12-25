//! The memory: how much of it is in use, and what it is made of.

use std::path::PathBuf;

use super::kernel::{self, Tree};

/// All in bytes. What is neither used nor cache is free.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub used: u64,
    /// Copies of files, which make room as soon as a program needs it.
    pub cache: u64,
    pub all: u64,
    /// What had to move to a disk or was packed, and how much could.
    pub swap: (u64, u64),
}

impl Memory {
    /// `info` is `/proc/meminfo`.
    pub fn of(info: &str) -> Option<Self> {
        let bytes = |name: &str| -> Option<u64> {
            let number = kernel::field(info, name)?.split_whitespace().next()?;
            number.parse::<u64>().ok().map(|kilobytes| kilobytes * 1024)
        };
        let all = bytes("MemTotal")?;
        let available = bytes("MemAvailable")?.min(all);
        // Some of what the kernel lists as cache cannot go, such as files that only live in memory. So the part that is
        // counted here is what can go, and not what has that name.
        let cache = available.saturating_sub(bytes("MemFree").unwrap_or(available));
        let swap = bytes("SwapTotal").unwrap_or(0);
        let left = bytes("SwapFree").unwrap_or(0);
        Some(Self { used: all - available, cache, all, swap: (swap.saturating_sub(left), swap) })
    }
}

/// Whether the memory packs what it has no room for, instead of moving it to a disk.
pub fn is_packed(tree: &Tree) -> bool {
    let swaps = tree.text("proc/swaps");
    let mut names = swaps.lines().skip(1).peekable();
    names.peek().is_some() && names.all(|line| line.starts_with("/dev/zram"))
}

/// One piece that can be taken out of the mainboard, or would be if it was not soldered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Module {
    /// What stands next to it on the mainboard, such as "DIMM_A2".
    pub place: String,
    pub size: u64,
    /// "DDR5"
    pub kind: String,
    /// Millions of transfers in a second, as they are set and not as they could be.
    pub speed: Option<u32>,
    pub maker: String,
    sensor: Option<PathBuf>,
}

impl Module {
    /// The answer comes over a slow wire, so this is nothing for every second. Most of DDR4 has no sensor.
    pub fn heat(&self) -> Option<f64> {
        self.sensor.as_ref().and_then(kernel::degrees)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Modules {
    pub list: Vec<Module>,
    /// How many there could be.
    pub places: usize,
}

impl Modules {
    /// The table of the mainboard is only for the administrator. While the computer starts, udev reads it and writes
    /// down what it says about the memory.
    pub fn read(tree: &Tree) -> Self {
        let facts = tree.text("run/udev/data/+dmi:id");
        let fact = |name: &str| {
            facts.lines().find_map(|line| line.strip_prefix("E:")?.strip_prefix(name)?.strip_prefix('='))
        };
        let places = fact("MEMORY_ARRAY_NUM_DEVICES").and_then(|text| text.parse().ok()).unwrap_or(0);
        let module = |number: usize| {
            let own = |name: &str| fact(&format!("MEMORY_DEVICE_{number}_{name}"));
            let speed = |name: &str| own(name).and_then(|text| text.parse().ok());
            Some(Module {
                // An empty place has no size.
                size: own("SIZE")?.parse().ok()?,
                place: own("LOCATOR").unwrap_or_default().into(),
                kind: own("TYPE").unwrap_or_default().into(),
                speed: speed("CONFIGURED_SPEED_MTS").or_else(|| speed("SPEED_MTS")),
                maker: maker(own("MANUFACTURER").unwrap_or_default()),
                sensor: None,
            })
        };
        // No mainboard has this many. A broken table must not keep anybody busy.
        let mut list: Vec<Module> = (0..places.min(64)).filter_map(module).collect();
        let sensors = sensors(tree);
        // Nothing says which sensor is on which module. Both are in the order of the places, so they only fit together
        // if there is one for each.
        if sensors.len() == list.len() {
            for (module, sensor) in list.iter_mut().zip(sensors) {
                module.sensor = Some(sensor);
            }
        }
        Self { list, places }
    }
}

/// In the order of their addresses, which the places on the mainboard decide.
fn sensors(tree: &Tree) -> Vec<PathBuf> {
    let address = |folder: &PathBuf| {
        let device = folder.join("device").canonicalize().unwrap_or_default();
        kernel::file_name(&device).to_string()
    };
    let mut found = kernel::sensors(tree, &["spd5118", "jc42"]);
    found.sort_by_key(address);
    found.into_iter().map(|folder| folder.join("temp1_input")).collect()
}

/// "G Skill Intl" → "G.Skill". Some only write down a number that nobody knows.
fn maker(name: &str) -> String {
    let is_code = name.starts_with("0x") || name.chars().all(|letter| letter.is_ascii_hexdigit());
    if is_code || matches!(name, "Unknown" | "Undefined" | "Not Specified" | "None" | "N/A") {
        return String::new();
    }
    if name.starts_with("G Skill") || name.starts_with("G.Skill") {
        return "G.Skill".into();
    }
    let ends =
        ["Intl", "International", "Technology", "Electronics", "Semiconductor", "Corporation", "Inc", "Co"];
    let is_end = |word: &&str| ends.contains(&word.trim_end_matches(['.', ',']));
    let words = name.split_whitespace().take_while(|word| !is_end(word));
    words.collect::<Vec<_>>().join(" ").trim_end_matches(',').into()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::engine::kernel::tests::Computer;

    /// Two of four places are in use, and both modules have a sensor.
    pub fn two_modules(computer: &Computer) {
        let own = |number: usize, place: &str| {
            format!(
                "E:MEMORY_DEVICE_{number}_SIZE=17179869184\nE:MEMORY_DEVICE_{number}_LOCATOR={place}\n\
                 E:MEMORY_DEVICE_{number}_TYPE=DDR5\nE:MEMORY_DEVICE_{number}_MANUFACTURER=G Skill Intl\n\
                 E:MEMORY_DEVICE_{number}_SPEED_MTS=4800\nE:MEMORY_DEVICE_{number}_CONFIGURED_SPEED_MTS=6000\n"
            )
        };
        let facts = format!(
            "I:1234\nE:MEMORY_ARRAY_NUM_DEVICES=4\nE:MEMORY_DEVICE_0_PRESENT=0\n{}{}",
            own(1, "DIMM_A2"),
            own(3, "DIMM_B2")
        );
        computer.write("run/udev/data/+dmi:id", facts);
        // The numbers of the sensors are the wrong way round.
        for (sensor, address, degrees) in [(6, "1-0053", "46500"), (7, "1-0051", "45000")] {
            computer.write(format!("sys/devices/i2c-1/{address}/name"), "spd5118");
            let folder = format!("sys/class/hwmon/hwmon{sensor}");
            computer.write_all(&folder, &[("name", "spd5118\n"), ("temp1_input", degrees)]);
            computer.link(&format!("{folder}/device"), &format!("../../../devices/i2c-1/{address}"));
        }
    }

    #[test]
    fn parts_add_up() {
        let info = "MemTotal: 2000 kB\nMemFree: 300 kB\nMemAvailable: 500 kB\nCached: 900 kB\nSwapCached: 1 kB\n\
                    SwapTotal: 100 kB\nSwapFree: 60 kB\n";
        let swap = (40 << 10, 100 << 10);
        let memory = Memory { used: 1500 << 10, cache: 200 << 10, all: 2000 << 10, swap };
        assert_eq!(Memory::of(info), Some(memory));
        assert_eq!(Memory::of(""), None);
    }

    #[test]
    fn modules_and_their_heat() {
        let computer = Computer::new("modules");
        assert_eq!(Modules::read(&computer.0), Modules::default());
        two_modules(&computer);
        let modules = Modules::read(&computer.0);
        assert_eq!((modules.places, modules.list.len()), (4, 2));
        let first = &modules.list[0];
        assert_eq!((&*first.place, first.size, &*first.kind), ("DIMM_A2", 16 << 30, "DDR5"));
        assert_eq!((first.speed, &*first.maker), (Some(6000), "G.Skill"));
        let heat: Vec<_> = modules.list.iter().map(Module::heat).collect();
        assert_eq!(heat, [Some(45.0), Some(46.5)]);
        // One sensor for two modules says nothing about either of them.
        computer.remove("sys/class/hwmon/hwmon6/name");
        assert!(Modules::read(&computer.0).list.iter().all(|module| module.heat().is_none()));
    }

    #[test]
    fn makers_are_short() {
        for (long, short) in [
            ("Samsung", "Samsung"),
            ("Micron Technology", "Micron"),
            ("SK Hynix", "SK Hynix"),
            ("04CB", ""),
            ("0x0198", ""),
            ("Unknown", ""),
        ] {
            assert_eq!(maker(long), short);
        }
    }

    #[test]
    fn packed_memory() {
        let computer = Computer::new("swaps");
        assert!(!is_packed(&computer.0));
        computer.write("proc/swaps", "Filename Type Size Used Priority\n/dev/zram0 partition 100 0 5\n");
        assert!(is_packed(&computer.0));
        let mixed =
            "Filename Type Size Used Priority\n/dev/zram0 partition 1 0 5\n/dev/nvme0n1p3 partition 1 0 1\n";
        computer.write("proc/swaps", mixed);
        assert!(!is_packed(&computer.0));
    }
}
