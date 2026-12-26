//! How busy the computer is, for the Overview. That takes well under a millisecond, the rest is waiting. The page about
//! performance asks for more, with the same parts: see `performance.rs`.

use std::time::{Duration, Instant};

use super::{
    gpu::{self, Card, Load},
    kernel::Tree,
    memory::Memory,
    processor::{Meter, Sensors},
    traffic::Disks,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vitals {
    /// How much of the processor is busy, from 0 to 1.
    pub processor: f64,
    /// Bytes in use, and all there are.
    pub memory: (u64, u64),
    /// Bytes per second.
    pub read: f64,
    pub written: f64,
    /// Degrees of the processor, and where it slows itself down.
    pub temperature: Option<f64>,
    pub limit: Option<f64>,
    pub graphics: Option<Load>,
    pub graphics_limit: Option<f64>,
}

/// Compares every look with the one before.
pub struct Watch {
    tree: Tree,
    before: Option<Instant>,
    processor: Meter,
    disks: Disks,
    /// Both are looked for when they are needed first.
    sensors: Option<Sensors>,
    cards: Option<Vec<Card>>,
}

impl Default for Watch {
    fn default() -> Self {
        Self::new(Tree::default())
    }
}

impl Watch {
    fn new(tree: Tree) -> Self {
        let disks = Disks::new(tree.clone());
        Self { tree, before: None, processor: Meter::default(), disks, sensors: None, cards: None }
    }

    /// Watches the computer for a while and says how it was. All numbers are about the time that really went by, so
    /// they are right even if a busy computer lets this wait. The first look has nothing to compare with, so its answer
    /// is empty.
    pub fn look(&mut self, time: Duration) -> Option<Vitals> {
        let graphics = self.before.and_then(|before| {
            let cards = self.cards.get_or_insert_with(|| Card::find_in(&self.tree).into_iter().collect());
            gpu::watch(cards, before + time).pop().flatten()
        });
        let now = Instant::now();
        let before = self.before.replace(now);
        let seconds = before.map_or(1.0, |before| now.duration_since(before).as_secs_f64().max(0.001));
        let (processor, _) = self.processor.look(&self.tree.text("proc/stat"));
        let disks = self.disks.look(seconds);
        before?;
        let sensors = self.sensors.get_or_insert_with(|| Sensors::find(&self.tree));
        let card = self.cards.as_mut().and_then(|cards| cards.first_mut());
        let memory = Memory::of(&self.tree.text("proc/meminfo")).unwrap_or_default();
        Some(Vitals {
            processor,
            memory: (memory.used, memory.all),
            read: disks.iter().map(|disk| disk.read).sum(),
            written: disks.iter().map(|disk| disk.written).sum(),
            temperature: sensors.warmth(),
            limit: sensors.limit(),
            graphics,
            graphics_limit: card.and_then(|card| card.limits().edge),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{gpu, kernel::tests::Computer, processor, traffic};

    #[test]
    fn the_second_look_has_an_answer() {
        let mut watch = Watch::default();
        let start = Instant::now();
        assert_eq!(watch.look(Duration::ZERO), None);
        assert!(watch.look(Duration::from_millis(50)).is_some());
        assert!(start.elapsed() >= Duration::from_millis(45));
    }

    #[test]
    fn numbers_for_the_overview() {
        let computer = Computer::new("vitals");
        let mut watch = Watch::new(computer.0.clone());
        assert_eq!(watch.look(Duration::ZERO), None);
        // Even a computer that says nothing gets an answer.
        assert_eq!(watch.look(Duration::ZERO), Some(Vitals::default()));

        processor::tests::ryzen(&computer);
        gpu::tests::radeon(&computer, "card1");
        traffic::tests::count(&computer, 0);
        computer.write("proc/stat", "cpu 10 0 0 90 0 0 0 0\n");
        computer.write("proc/meminfo", "MemTotal: 2000 kB\nMemAvailable: 500 kB\n");
        let mut watch = Watch::new(computer.0.clone());
        watch.look(Duration::ZERO);
        traffic::tests::count(&computer, 1 << 20);
        computer.write("proc/stat", "cpu 40 0 0 160 0 0 0 0\n");
        let vitals = watch.look(Duration::from_millis(1)).unwrap();
        assert_eq!((vitals.processor, vitals.memory), (0.3, (1500 << 10, 2000 << 10)));
        assert_eq!((vitals.temperature, vitals.graphics.unwrap().busy), (Some(72.5), 0.98));
        // AMD tells nobody about the limit of its processors.
        assert_eq!((vitals.limit, vitals.graphics_limit), (None, Some(100.0)));
        assert!(vitals.read > 0.0 && (vitals.written - 2.0 * vitals.read).abs() < 1.0);
    }
}
