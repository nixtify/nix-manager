//! How busy the computer is, read from the files of the kernel. That takes well under a millisecond, the rest is
//! waiting.

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use super::{
    facts,
    gpu::{Card, Load},
};

/// The size of a sector in the numbers of the kernel, whatever the disk itself uses.
const SECTOR: u64 = 512;
/// A graphics card only says what it does right now, so it is asked again and again, and the middle counts.
const AGAIN: Duration = Duration::from_millis(125);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vitals {
    /// How much of the processor is busy, from 0 to 1.
    pub processor: f64,
    /// Bytes in use, and all there are.
    pub memory: (u64, u64),
    /// Bytes per second.
    pub read: f64,
    pub written: f64,
    /// Degrees of the processor.
    pub temperature: Option<f64>,
    pub graphics: Option<Load>,
}

/// Numbers of the kernel that only ever grow.
#[derive(Clone, Copy, Default)]
struct Counters {
    /// Time that the processor worked, and all the time there was.
    processor: (u64, u64),
    /// Read and written.
    disks: (u64, u64),
}

/// Compares every look with the one before.
#[derive(Default)]
pub struct Watch {
    before: Option<(Instant, Counters)>,
    /// Where the temperature is, once somebody has looked for it.
    sensor: Option<Option<PathBuf>>,
    card: Option<Option<Card>>,
}

impl Watch {
    /// Watches the computer for a while and says how it was. All numbers are about the time that really went by, so
    /// they are right even if a busy computer lets this wait. The first look has nothing to compare with, so its
    /// answer is empty.
    pub fn look(&mut self, time: Duration) -> Option<Vitals> {
        let graphics = self.before.map(|(since, _)| since + time).and_then(|end| self.watch_card(end));
        let read = |path: &str| fs::read_to_string(path).unwrap_or_default();
        let counters = Counters {
            processor: processor(&read("/proc/stat")),
            disks: disks(&read("/proc/diskstats"), is_disk()),
        };
        let (since, before) = self.before.replace((Instant::now(), counters))?;
        let seconds = since.elapsed().as_secs_f64().max(0.001);
        // A disk that was taken away takes its numbers with it.
        let speed = |now: u64, before: u64| now.saturating_sub(before) as f64 / seconds;
        let part = |now: u64, before: u64| now.saturating_sub(before) as f64;
        let all = part(counters.processor.1, before.processor.1);
        let busy = part(counters.processor.0, before.processor.0);
        let sensor = self.sensor.get_or_insert_with(find_sensor);
        Some(Vitals {
            processor: if all > 0.0 { (busy / all).clamp(0.0, 1.0) } else { 0.0 },
            memory: facts::memory(&read("/proc/meminfo")).unwrap_or_default(),
            read: speed(counters.disks.0, before.disks.0),
            written: speed(counters.disks.1, before.disks.1),
            temperature: sensor.as_deref().and_then(degrees),
            graphics,
        })
    }

    /// Waits until then, and keeps an eye on the graphics card.
    fn watch_card(&mut self, end: Instant) -> Option<Load> {
        let card = self.card.get_or_insert_with(Card::find);
        let (mut last, mut sum, mut count) = (None, 0.0, 0);
        loop {
            if let Some(load) = card.as_mut().and_then(Card::look) {
                sum += load.busy;
                count += 1;
                last = Some(load);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return last.map(|load| Load { busy: sum / f64::from(count), ..load });
            }
            thread::sleep(if card.is_some() { left.min(AGAIN) } else { left });
        }
    }
}

fn number(text: Option<&str>) -> u64 {
    text.and_then(|text| text.parse().ok()).unwrap_or(0)
}

fn processor(stat: &str) -> (u64, u64) {
    let line = stat.lines().find_map(|line| line.strip_prefix("cpu ")).unwrap_or_default();
    // User, nice, system, idle, waiting for a disk, two kinds of interrupts, and time taken by other computers. What
    // comes after that is counted in the first ones already.
    let times: Vec<u64> = line.split_whitespace().take(8).map(|text| number(Some(text))).collect();
    let all = times.iter().sum::<u64>();
    let idle = times.iter().skip(3).take(2).sum::<u64>();
    (all - idle, all)
}

/// Says which names are real disks. Their parts, and what lies above them, would count everything twice. Where nothing
/// is real, as in some containers, everything counts.
fn is_disk() -> impl Fn(&str) -> bool {
    let entries = fs::read_dir("/sys/block").into_iter().flatten().flatten();
    let real: Vec<String> = entries
        .filter(|entry| entry.path().join("device").exists())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    move |name| real.is_empty() || real.iter().any(|one| one == name)
}

fn disks(stats: &str, is_real: impl Fn(&str) -> bool) -> (u64, u64) {
    let lines = stats.lines().map(|line| line.split_whitespace().collect::<Vec<_>>());
    lines.filter(|line| line.get(2).is_some_and(|name| is_real(name))).fold((0, 0), |sum, line| {
        let bytes = |place: usize| number(line.get(place).copied()) * SECTOR;
        (sum.0 + bytes(5), sum.1 + bytes(9))
    })
}

/// The sensor of the processor. Others would say something about a disk or a battery.
fn find_sensor() -> Option<PathBuf> {
    let folders = |path: &str| {
        let mut all: Vec<PathBuf> =
            fs::read_dir(path).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        all.sort();
        all
    };
    let says = |path: PathBuf| fs::read_to_string(path).unwrap_or_default().trim().to_string();
    let known = ["coretemp", "k10temp", "zenpower", "cpu_thermal"];
    let chip = folders("/sys/class/hwmon")
        .into_iter()
        .find(|folder| known.contains(&says(folder.join("name")).as_str()))
        .map(|folder| folder.join("temp1_input"));
    let zone = || {
        folders("/sys/class/thermal")
            .into_iter()
            .find(|folder| matches!(says(folder.join("type")).as_str(), "x86_pkg_temp" | "cpu-thermal"))
            .map(|folder| folder.join("temp"))
    };
    chip.filter(|path| degrees(path).is_some()).or_else(zone)
}

pub fn degrees(path: &Path) -> Option<f64> {
    let text = fs::read_to_string(path).ok()?;
    let degrees = text.trim().parse::<f64>().ok()? / 1000.0;
    // Sensors that are asleep say zero or nonsense.
    (1.0..150.0).contains(&degrees).then_some(degrees)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_of_the_kernel() {
        let stat = "cpu  10 1 5 80 4 0 1 2 7 0\ncpu0 10 1 5 80 4 0 1 2 7 0\n";
        assert_eq!(processor(stat), (19, 103));
        assert_eq!(processor(""), (0, 0));
        let stats = " 259 0 nvme0n1 5 0 100 1 6 0 200 2 0 1 3\n 259 1 nvme0n1p1 5 0 100 1 6 0 200 2 0 1 3\n";
        assert_eq!(disks(stats, |name| name == "nvme0n1"), (100 * SECTOR, 200 * SECTOR));
    }

    #[test]
    fn the_second_look_has_an_answer() {
        let mut watch = Watch::default();
        assert_eq!(watch.look(Duration::ZERO), None);
        let start = Instant::now();
        assert!(watch.look(Duration::from_millis(50)).is_some());
        assert!(start.elapsed() >= Duration::from_millis(45));
    }
}
