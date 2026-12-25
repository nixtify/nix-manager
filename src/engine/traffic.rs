//! What goes through the disks and the network.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use super::kernel::{self, Tree};

/// The size of a sector in the numbers of the kernel, whatever the disk itself uses.
const SECTOR: u64 = 512;

/// Counters by the name of a device, compared with the last time.
#[derive(Default)]
struct Counters<const N: usize>(HashMap<String, [u64; N]>);

impl<const N: usize> Counters<N> {
    /// How much each one grew in a second. A device that is new has nothing to compare with, and one that was taken
    /// away takes its numbers with it.
    fn speeds(&mut self, now: &[(String, [u64; N])], seconds: f64) -> Vec<[f64; N]> {
        let speed = |(name, now): &(String, [u64; N])| {
            let before = self.0.get(name).unwrap_or(now);
            std::array::from_fn(|place| now[place].saturating_sub(before[place]) as f64 / seconds)
        };
        let speeds = now.iter().map(speed).collect();
        self.0 = now.iter().cloned().collect();
        speeds
    }
}

/// Which devices are real. What lies above or below a disk counts the same bytes once more, and so does a tunnel in a
/// network. The answer for a name stays, so only new names are looked for.
struct Real {
    folder: PathBuf,
    known: HashMap<String, bool>,
}

impl Real {
    fn new(folder: PathBuf) -> Self {
        Self { folder, known: HashMap::new() }
    }

    /// Where nothing is real, as in some containers, everything counts.
    fn only<T>(&mut self, mut all: Vec<(String, T)>) -> Vec<(String, T)> {
        self.known.retain(|name, _| all.iter().any(|(other, _)| other == name));
        for (name, _) in &all {
            if !self.known.contains_key(name) {
                self.known.insert(name.clone(), is_real(&self.folder.join(name.replace('/', "!"))));
            }
        }
        if self.known.values().any(|is_real| *is_real) {
            all.retain(|(name, _)| self.known[name]);
        }
        all
    }
}

fn is_real(folder: &Path) -> bool {
    // A disk that can be reached in several ways also appears once for each way, and these are hidden.
    folder.join("device").exists() && kernel::number::<u8>(folder.join("hidden")) != Some(1)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    pub name: String,
    /// Bytes per second.
    pub read: f64,
    pub written: f64,
    /// The part of the time in which there was something to do, from 0 to 1. Fast disks do many things at once, so 1
    /// does not mean that they are at their limit.
    pub busy: f64,
    /// Bytes read and written since the start.
    pub total: (u64, u64),
}

pub struct Disks {
    tree: Tree,
    real: Real,
    counters: Counters<3>,
}

impl Disks {
    pub fn new(tree: Tree) -> Self {
        Self { real: Real::new(tree.at("sys/block")), tree, counters: Counters::default() }
    }

    /// Every real disk, in the time since the last look.
    pub fn look(&mut self, seconds: f64) -> Vec<Disk> {
        let now = self.real.only(disks(&self.tree.text("proc/diskstats")));
        let speeds = self.counters.speeds(&now, seconds);
        let disk = |((name, [read, written, _]), speed): ((String, [u64; 3]), [f64; 3])| Disk {
            name,
            read: speed[0],
            written: speed[1],
            busy: (speed[2] / 1000.0).min(1.0),
            total: (read, written),
        };
        now.into_iter().zip(speeds).map(disk).collect()
    }
}

/// Bytes read, bytes written, and milliseconds in which the disk was busy.
fn disks(stats: &str) -> Vec<(String, [u64; 3])> {
    let line = |line: &str| {
        let fields: Vec<&str> = line.split_ascii_whitespace().collect();
        let number = |place: usize| fields.get(place).and_then(|text| text.parse::<u64>().ok()).unwrap_or(0);
        Some(((*fields.get(2)?).to_string(), [number(5) * SECTOR, number(9) * SECTOR, number(12)]))
    };
    stats.lines().filter_map(line).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub name: String,
    /// Bytes per second.
    pub received: f64,
    pub sent: f64,
    /// Bytes received and sent since the start.
    pub total: (u64, u64),
    /// Packets that got lost, and broken ones, since the start.
    pub lost: u64,
    pub broken: u64,
}

pub struct Networks {
    tree: Tree,
    real: Real,
    counters: Counters<2>,
}

impl Networks {
    pub fn new(tree: Tree) -> Self {
        Self { real: Real::new(tree.at("sys/class/net")), tree, counters: Counters::default() }
    }

    pub fn look(&mut self, seconds: f64) -> Vec<Network> {
        let now = self.real.only(networks(&self.tree.text("proc/net/dev")));
        let bytes: Vec<_> =
            now.iter().map(|(name, one)| (name.clone(), [one.total.0, one.total.1])).collect();
        let speeds = self.counters.speeds(&bytes, seconds);
        let with = |((_, network), [received, sent]): ((String, Network), [f64; 2])| Network {
            received,
            sent,
            ..network
        };
        now.into_iter().zip(speeds).map(with).collect()
    }
}

fn networks(stats: &str) -> Vec<(String, Network)> {
    let line = |line: &str| {
        let (name, rest) = line.split_once(':')?;
        let name = name.trim().to_string();
        let fields: Vec<u64> = rest.split_ascii_whitespace().map(|text| text.parse().unwrap_or(0)).collect();
        // Bytes, packets, broken, lost, and four more. First what came in, then the same again for what went out.
        let both = |place: usize| Some(fields.get(place)? + fields.get(place + 8)?);
        let network = Network {
            name: name.clone(),
            total: (*fields.first()?, *fields.get(8)?),
            broken: both(2)?,
            lost: both(3)?,
            ..Network::default()
        };
        // What a computer sends to itself never leaves it.
        (name != "lo").then_some((name, network))
    };
    // The first two lines are the head of a table.
    stats.lines().skip(2).filter_map(line).collect()
}

/// What a disk is. This stays the same.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AboutDisk {
    pub name: String,
    pub model: String,
    sensor: Option<PathBuf>,
}

impl AboutDisk {
    pub fn read(tree: &Tree, name: &str) -> Self {
        let folder = tree.at("sys/block").join(name.replace('/', "!"));
        let device = folder.join("device");
        // Only for this kind. The same question keeps some hard disks from falling asleep.
        let is_modern = name.starts_with("nvme");
        let sensors = kernel::folder(&device).into_iter().filter(|_| is_modern);
        let sensor = sensors.map(|path| path.join("temp1_input")).find(|path| path.exists());
        Self { name: name.into(), model: kernel::word(device.join("model")).unwrap_or_default(), sensor }
    }

    /// The disk has to answer this itself, and leaves its rest for that. So this is nothing for every second.
    pub fn heat(&self) -> Option<f64> {
        self.sensor.as_ref().and_then(kernel::degrees)
    }
}

/// How a device reaches the network.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AboutNetwork {
    pub name: String,
    pub is_wireless: bool,
    /// Bits per second. Only a cable has a fixed speed.
    pub speed: Option<f64>,
}

impl AboutNetwork {
    pub fn read(tree: &Tree, name: &str) -> Self {
        let folder = tree.at("sys/class/net").join(name);
        Self {
            name: name.into(),
            is_wireless: ["wireless", "phy80211"].iter().any(|part| folder.join(part).exists()),
            // Without a cable this is -1 or an error.
            speed: kernel::number::<f64>(folder.join("speed"))
                .filter(|&mega| mega > 0.0)
                .map(|mega| mega * 1e6),
        }
    }
}

/// The network that everything goes through which has no other way. A tunnel can take its place, and then it is the
/// real one with the most traffic.
pub fn main_network(tree: &Tree, networks: &[Network]) -> Option<String> {
    let routes = tree.text("proc/net/route");
    let route = |line: &str| {
        let fields: Vec<&str> = line.split_ascii_whitespace().collect();
        let (name, target, metric) = (*fields.first()?, *fields.get(1)?, fields.get(6)?.parse::<u32>().ok()?);
        let is_real = networks.iter().any(|network| network.name == name);
        (target == "00000000" && is_real).then(|| (metric, name.to_string()))
    };
    let busiest = || networks.iter().max_by_key(|network| network.total.0 + network.total.1);
    let first = routes.lines().skip(1).filter_map(route).min().map(|(_, name)| name);
    first.or_else(|| busiest().map(|network| network.name.clone()))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::engine::kernel::tests::Computer;

    /// Writes the numbers of a disk with one part, and of a real network next to a tunnel.
    pub fn count(computer: &Computer, bytes: u64) {
        let sectors = bytes / SECTOR;
        let disk = format!("5 0 {sectors} 1 6 0 {} 2 0 {} 3", sectors * 2, bytes / 10_000);
        let stats = format!(" 259 0 nvme0n1 {disk}\n 259 1 nvme0n1p1 {disk}\n 252 0 dm-0 {disk}\n");
        computer.write("proc/diskstats", stats);
        let network = format!("{bytes} 9 1 2 0 0 0 0 {} 9 3 4 0 0 0 0", bytes / 2);
        let head = "Inter-| Receive | Transmit\n face |bytes packets |bytes packets\n";
        computer
            .write("proc/net/dev", format!("{head}    lo: {network}\nenp7s0: {network}\n  wg0: {network}\n"));
        computer.write("sys/block/nvme0n1/device/model", "Fast Disk 1TB   \n");
        computer.write("sys/block/nvme0n1/device/hwmon1/temp1_input", "44850\n");
        computer.write("sys/block/dm-0/dm/name", "secret\n");
        computer.write("sys/class/net/enp7s0/device/vendor", "0x8086\n");
        computer.write("sys/class/net/enp7s0/speed", "2500\n");
    }

    #[test]
    fn bytes_are_counted_once() {
        let computer = Computer::new("disks");
        let mut disks = Disks::new(computer.0.clone());
        assert!(disks.look(1.0).is_empty());
        count(&computer, 1_024_000);
        let first = disks.look(1.0);
        assert_eq!((first.len(), first[0].read, first[0].total), (1, 0.0, (1_024_000, 2_048_000)));
        count(&computer, 5_120_000);
        let disk = disks.look(2.0).remove(0);
        assert_eq!((&*disk.name, disk.read, disk.written), ("nvme0n1", 2_048_000.0, 4_096_000.0));
        assert_eq!(disk.busy, 0.205);
        // Another disk took its place, and starts at nothing.
        count(&computer, 0);
        assert_eq!(disks.look(1.0)[0].read, 0.0);
    }

    #[test]
    fn hidden_ways_to_a_disk() {
        let computer = Computer::new("hidden");
        count(&computer, 512);
        computer.write("sys/block/nvme0c0n1/device/model", "Fast Disk 1TB\n");
        computer.write("sys/block/nvme0c0n1/hidden", "1\n");
        let line = "5 0 1 1 6 0 1 2 0 1 3\n";
        computer.write("proc/diskstats", format!("259 0 nvme0n1 {line}259 1 nvme0c0n1 {line}"));
        let names: Vec<_> =
            Disks::new(computer.0.clone()).look(1.0).into_iter().map(|disk| disk.name).collect();
        assert_eq!(names, ["nvme0n1"]);
        // Without any real one, as in a container, all of them count.
        computer.remove("sys/block");
        assert_eq!(Disks::new(computer.0.clone()).look(1.0).len(), 2);
    }

    #[test]
    fn a_network_and_a_tunnel() {
        let computer = Computer::new("networks");
        let mut networks = Networks::new(computer.0.clone());
        assert!(networks.look(1.0).is_empty());
        count(&computer, 1000);
        networks.look(1.0);
        count(&computer, 9000);
        let seen = networks.look(2.0);
        let one = &seen[0];
        assert_eq!((seen.len(), one.received, one.sent), (1, 4000.0, 2000.0));
        assert_eq!((one.total, one.broken, one.lost), ((9000, 4500), 4, 6));

        assert_eq!(main_network(&computer.0, &seen).as_deref(), Some("enp7s0"));
        let other = Network { name: "wlp1s0".into(), ..Network::default() };
        let both = [seen[0].clone(), other];
        let routes = "Iface Destination Gateway Flags RefCnt Use Metric Mask\nwg0 00000000 0 1 0 0 5 0\n\
                      enp7s0 00000000 0 3 0 0 600 0\nwlp1s0 00000000 0 3 0 0 100 0\nwlp1s0 0000A8C0 0 1 0 0 1 0\n";
        computer.write("proc/net/route", routes);
        assert_eq!(main_network(&computer.0, &both).as_deref(), Some("wlp1s0"));
        assert_eq!(main_network(&computer.0, &[]), None);
    }

    #[test]
    fn facts_about_devices() {
        let computer = Computer::new("devices");
        count(&computer, 0);
        let disk = AboutDisk::read(&computer.0, "nvme0n1");
        assert_eq!((&*disk.model, disk.heat()), ("Fast Disk 1TB", Some(44.85)));
        // A hard disk is never asked how warm it is.
        computer.write("sys/block/sda/device/hwmon2/temp1_input", "33000\n");
        assert_eq!(AboutDisk::read(&computer.0, "sda").heat(), None);
        let cable = AboutNetwork::read(&computer.0, "enp7s0");
        assert_eq!((cable.is_wireless, cable.speed), (false, Some(2.5e9)));
        computer.write("sys/class/net/wlp1s0/phy80211/name", "phy0\n");
        computer.write("sys/class/net/wlp1s0/speed", "-1\n");
        let air = AboutNetwork::read(&computer.0, "wlp1s0");
        assert_eq!((air.is_wireless, air.speed), (true, None));
    }
}
