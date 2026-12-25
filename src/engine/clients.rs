//! What single processes do on the graphics cards. The driver says so for every file that a process has opened to talk
//! to a card, and only to the owner. NVIDIA does not do this.

use std::{
    collections::{HashMap, HashSet},
    fs,
    time::Instant,
};

use super::{
    gpu::Card,
    kernel::{Reader, Tree},
};

/// A card, and the number that its driver has for one user of it. A process can have the same one open several times,
/// and can share it with others, but it only works once.
type Key = (usize, u64);

/// Going through the files of a process takes longer than everything else about it. If nothing new was there, the next
/// time is this many looks away at most.
const LONGEST_WAIT: u32 = 64;

/// What a process has done on all cards since the last look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Use {
    /// The part that had the most to do, from 0 to 1.
    pub busy: f64,
    pub memory: u64,
}

/// The files of one process that lead to a card, one for each user.
#[derive(Debug, Default)]
pub struct Files {
    list: Vec<Open>,
    /// How many looks it takes until the next search, and how many of these are left.
    wait: u32,
    left: u32,
}

#[derive(Clone, Copy, Debug)]
struct Open {
    file: u32,
    card: usize,
    /// What it had in memory when somebody asked last.
    memory: u64,
}

struct Seen {
    when: Instant,
    /// How long each part of the card has worked, for the driver of Intel in steps of its own clock.
    engines: Vec<(Box<str>, u64, u64)>,
    round: u64,
}

pub struct Clients {
    tree: Tree,
    /// The cards behind "/dev/dri/renderD128".
    nodes: HashMap<String, usize>,
    seen: HashMap<Key, Seen>,
    round: u64,
    cards: Vec<State>,
    /// A card can be asked again, so there may be users of it that nobody has seen yet.
    has_woken: bool,
}

#[derive(Clone, Copy)]
struct State {
    is_left_alone: bool,
    sleeps: bool,
    borrows: bool,
    /// What all processes of the user together do on it.
    busy: f64,
}

impl Clients {
    pub fn new(tree: Tree) -> Self {
        let (nodes, seen, cards) = (HashMap::new(), HashMap::new(), Vec::new());
        Self { tree, nodes, seen, round: 0, cards, has_woken: false }
    }

    /// Starts a new look at all processes.
    pub fn start(&mut self, cards: &[Card]) {
        if self.cards.len() != cards.len() {
            let nodes = cards.iter().enumerate().flat_map(|(place, card)| {
                card.nodes().into_iter().map(move |node| (format!("/dev/dri/{node}"), place))
            });
            self.nodes = nodes.collect();
        }
        let state = |card: &Card| {
            let is_left_alone = card.is_left_alone();
            State {
                is_left_alone,
                sleeps: is_left_alone && card.sleeps(),
                borrows: card.borrows(),
                busy: 0.0,
            }
        };
        let before = std::mem::replace(&mut self.cards, cards.iter().map(state).collect());
        let mut both = before.iter().zip(&self.cards);
        self.has_woken = both.any(|(before, now)| before.is_left_alone && !now.is_left_alone);
        self.round += 1;
        // Those that are gone. A card that is left alone for a while keeps its numbers.
        self.seen.retain(|key, seen| self.round - seen.round < 3 || self.cards[key.0].is_left_alone);
    }

    /// Goes through the processes in the same order every time, so that what they share always counts for the same one.
    /// Nothing if the process has nothing to do with any card.
    pub fn look(
        &mut self,
        process: u32,
        files: &mut Files,
        did_work: bool,
        reader: &mut Reader,
    ) -> Option<Use> {
        if self.nodes.is_empty() {
            return None;
        }
        // A process that did nothing has not opened anything either.
        files.left = files.left.saturating_sub(u32::from(did_work));
        if files.left == 0 || self.has_woken {
            let before = files.list.len();
            self.search(process, files, reader);
            let has_news = files.list.len() != before;
            files.wait = if has_news { 1 } else { (files.wait * 4).clamp(1, LONGEST_WAIT) };
            files.left = files.wait;
        }
        if files.list.is_empty() {
            return None;
        }
        let mut sum = Use::default();
        files.list.retain_mut(|open| {
            let state = self.cards[open.card];
            if state.is_left_alone {
                // Some drivers wake the card up for the answer. While it is only idle, its memory stays as it was.
                open.memory = if state.sleeps { 0 } else { open.memory };
                sum.memory += open.memory;
                return true;
            }
            let text = reader.read(format_args!("proc/{process}/fdinfo/{}", open.file));
            let Some(sheet) = text.as_deref().and_then(Sheet::of) else {
                // It was closed, and there may be a new one.
                files.left = 0;
                return false;
            };
            let one = self.count((open.card, sheet.client), &sheet, state.borrows);
            open.memory = one.memory;
            sum = Use { busy: sum.busy + one.busy, memory: sum.memory + one.memory };
            true
        });
        sum.busy = sum.busy.min(1.0);
        Some(sum)
    }

    pub fn work_on_cards(&self) -> impl Iterator<Item = f64> {
        self.cards.iter().map(|card| card.busy.min(1.0))
    }

    /// Those of a card that is left alone stay as they were, because nobody can ask who they belong to.
    fn search(&self, process: u32, files: &mut Files, reader: &mut Reader) {
        files.list.retain(|open| self.cards[open.card].is_left_alone);
        let mut users = HashSet::new();
        let folder = self.tree.at(format!("proc/{process}/fd"));
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let target = fs::read_link(entry.path()).ok();
            let card = target.and_then(|target| self.nodes.get(target.to_str()?).copied());
            let Some(card) = card.filter(|&card| !self.cards[card].is_left_alone) else { continue };
            let Some(file) = entry.file_name().to_str().and_then(|name| name.parse().ok()) else { continue };
            let text = reader.read(format_args!("proc/{process}/fdinfo/{file}"));
            let user = text.as_deref().and_then(Sheet::of).map(|sheet| sheet.client);
            if user.is_some_and(|user| users.insert((card, user))) {
                files.list.push(Open { file, card, memory: 0 });
            }
        }
    }

    fn count(&mut self, key: Key, sheet: &Sheet, borrows: bool) -> Use {
        let now = Instant::now();
        let seen = self.seen.entry(key).or_insert(Seen { when: now, engines: Vec::new(), round: 0 });
        if seen.round == self.round {
            // Another process shares this one, and it was counted there.
            return Use::default();
        }
        seen.round = self.round;
        let passed = now.duration_since(seen.when).as_nanos() as f64;
        let mut busiest: f64 = 0.0;
        for engine in &sheet.engines {
            let all = engine.all.unwrap_or(0);
            let Some((_, work, time)) = seen.engines.iter_mut().find(|(name, ..)| **name == *engine.name)
            else {
                seen.engines.push((engine.name.into(), engine.work, all));
                continue;
            };
            // Without steps of its own, it is measured with the time that went by here.
            let passed = if engine.all.is_some() { all.saturating_sub(*time) as f64 } else { passed };
            // The number can fall a bit when something ends, and catches up again later.
            if passed > 0.0 && engine.work > *work {
                busiest = busiest.max((engine.work - *work) as f64 / passed / engine.count.max(1) as f64);
            }
            (*work, *time) = ((*work).max(engine.work), all);
        }
        seen.when = now;
        self.cards.get_mut(key.0).into_iter().for_each(|card| card.busy += busiest);
        let memory = sheet.own + if borrows { sheet.borrowed } else { 0 };
        Use { busy: busiest.min(1.0), memory }
    }
}

/// What `/proc/<pid>/fdinfo/<file>` says about a card. The form is the same for all drivers.
#[derive(Debug, Default, PartialEq)]
struct Sheet<'a> {
    client: u64,
    engines: Vec<Engine<'a>>,
    /// Bytes in the memory of the card, and in that of the computer.
    own: u64,
    borrowed: u64,
}

/// A part of a card that works on its own, for example the one for films.
#[derive(Debug, Default, PartialEq)]
struct Engine<'a> {
    name: &'a str,
    work: u64,
    /// The steps that went by, if `work` is counted in steps and not in nanoseconds.
    all: Option<u64>,
    /// How many of this kind there are.
    count: u64,
}

impl<'a> Sheet<'a> {
    fn of(text: &'a str) -> Option<Self> {
        let (mut sheet, mut client) = (Self::default(), None);
        // Older drivers only have the second one of these, newer ones have both.
        let (mut resident, mut memory) = (None, (0, 0));
        for line in text.lines().filter_map(|line| line.strip_prefix("drm-")) {
            let Some((name, value)) = line.split_once(':') else { continue };
            let mut words = value.split_whitespace();
            let Some(number) = words.next().and_then(|word| word.parse::<u64>().ok()) else { continue };
            let bytes = number
                * match words.next() {
                    Some("KiB") => 1 << 10,
                    Some("MiB") => 1 << 20,
                    _ => 1,
                };
            let add = |sum: &mut (u64, u64), region: &str| {
                if region.starts_with("vram") || region.starts_with("local") {
                    sum.0 += bytes;
                } else if region.starts_with("gtt") || region.starts_with("system") {
                    sum.1 += bytes;
                }
            };
            if name == "client-id" {
                client = Some(number);
            } else if let Some(name) = name.strip_prefix("engine-capacity-") {
                sheet.engine(name).count = number;
            } else if let Some(name) = name.strip_prefix("engine-").or_else(|| name.strip_prefix("cycles-")) {
                sheet.engine(name).work = number;
            } else if let Some(name) = name.strip_prefix("total-cycles-") {
                sheet.engine(name).all = Some(number);
            } else if let Some(region) = name.strip_prefix("resident-") {
                add(resident.get_or_insert((0, 0)), region);
            } else if let Some(region) = name.strip_prefix("memory-") {
                add(&mut memory, region);
            }
        }
        (sheet.own, sheet.borrowed) = resident.unwrap_or(memory);
        sheet.client = client?;
        Some(sheet)
    }

    fn engine(&mut self, name: &'a str) -> &mut Engine<'a> {
        let place = self.engines.iter().position(|engine| engine.name == name).unwrap_or_else(|| {
            self.engines.push(Engine { name, ..Engine::default() });
            self.engines.len() - 1
        });
        &mut self.engines[place]
    }
}

#[cfg(test)]
pub mod tests {
    use std::{thread, time::Duration};

    use super::*;
    use crate::engine::{gpu, kernel::tests::Computer};

    /// Opens the card a few times. `files` says which numbers belong to which user.
    pub fn open(computer: &Computer, process: u32, files: &[(u32, u64)], work: u64, kilobytes: u64) {
        for (file, user) in files {
            computer.link(&format!("proc/{process}/fd/{file}"), "/dev/dri/renderD128");
            let text = format!(
                "pos:\t0\nflags:\t02\ndrm-driver:\tamdgpu\ndrm-client-id:\t{user}\n\
                 drm-pdev:\t0000:03:00.0\ndrm-memory-vram:\t9 KiB\ndrm-total-vram:\t{kilobytes} KiB\n\
                 drm-resident-vram:\t{kilobytes} KiB\ndrm-resident-gtt:\t64 KiB\n\
                 drm-engine-gfx:\t{work} ns\ndrm-engine-dec:\t10 ns\n"
            );
            computer.write(format!("proc/{process}/fdinfo/{file}"), text);
        }
    }

    #[test]
    fn nothing_is_counted_twice() {
        let computer = Computer::new("clients");
        gpu::tests::radeon(&computer, "card1");
        let mut cards = Card::all(&computer.0);
        // The same user three times, another one, and a file that is something else.
        let first = [(7, 21), (8, 21), (12, 21), (9, 22)];
        open(&computer, 100, &first, 0, 1024);
        computer.link("proc/100/fd/3", "/dev/null");
        // A child that has all of it from its parent.
        open(&computer, 101, &first, 0, 1024);
        open(&computer, 102, &[(4, 30)], 0, 2048);
        computer.link("proc/103/fd/3", "/dev/null");

        let (mut clients, mut reader) = (Clients::new(computer.0.clone()), Reader::new(computer.0.clone()));
        let mut files: Vec<Files> = (0..4).map(|_| Files::default()).collect();
        let mut look = |clients: &mut Clients, cards: &[Card]| -> Vec<Option<Use>> {
            clients.start(cards);
            let numbers = files.iter_mut().zip(100..);
            numbers.map(|(files, number)| clients.look(number, files, true, &mut reader)).collect()
        };
        let memory = |megabytes: u64| Some(Use { busy: 0.0, memory: megabytes << 20 });
        assert_eq!(look(&mut clients, &cards), [memory(2), memory(0), memory(2), None]);

        let start = Instant::now();
        thread::sleep(Duration::from_millis(100));
        for (number, users) in [(100, &first[..]), (101, &first), (102, &[(4, 30)])] {
            open(&computer, number, users, 20_000_000, 1024);
        }
        let seen = look(&mut clients, &cards);
        let most = 20.0 / 100.0;
        let least = 20.0 / start.elapsed().as_secs_f64() / 1000.0;
        // Two users with the same work, one after the other.
        let busy = |place: usize| seen[place].unwrap().busy;
        assert!((2.0 * least * 0.99..=2.0 * most).contains(&busy(0)), "{}", busy(0));
        assert_eq!((busy(1), seen[3]), (0.0, None));
        assert!((least * 0.99..=most).contains(&busy(2)));

        // A number that falls says nothing, and a file that was closed is gone.
        open(&computer, 102, &[(4, 30)], 10, 512);
        computer.remove("proc/100/fdinfo/9");
        let seen = look(&mut clients, &cards);
        assert_eq!((seen[0], seen[2]), (memory(1), Some(Use { busy: 0.0, memory: 512 << 10 })));

        // A card that sleeps is not asked, and forgets what was in its memory.
        computer.write("sys/class/drm/card1/device/power/runtime_status", "suspended\n");
        cards[0].look();
        let guard = gpu::tests::Guard::new(&computer.0.at("proc"));
        assert_eq!(look(&mut clients, &cards), [memory(0), memory(0), memory(0), None]);
        assert_eq!(guard.opened(), Vec::<std::path::PathBuf>::new());
        computer.write("sys/class/drm/card1/device/power/runtime_status", "active\n");
        assert_eq!(look(&mut clients, &cards)[0], memory(1));
    }

    #[test]
    fn every_driver_has_its_own_lines() {
        let text = "drm-client-id:\t5\ndrm-engine-render:\t100 ns\ndrm-engine-video:\t8 ns\n\
                    drm-engine-capacity-video:\t2\ndrm-resident-system0:\t3 MiB\ndrm-shared-system0:\t1 MiB\n";
        let sheet = Sheet::of(text).unwrap();
        assert_eq!((sheet.client, sheet.own, sheet.borrowed), (5, 0, 3 << 20));
        let video = Engine { name: "video", work: 8, all: None, count: 2 };
        assert_eq!(sheet.engines, [Engine { name: "render", work: 100, ..Engine::default() }, video]);

        let text =
            "drm-client-id:\t7\ndrm-cycles-rcs:\t40\ndrm-total-cycles-rcs:\t1000\ndrm-memory-vram0:\t2 KiB\n";
        let sheet = Sheet::of(text).unwrap();
        assert_eq!(sheet.engines, [Engine { name: "rcs", work: 40, all: Some(1000), count: 0 }]);
        assert_eq!(sheet.own, 2 << 10);
        let mut clients = Clients::new(Tree::default());
        clients.start(&[]);
        clients.count((0, 7), &sheet, false);
        clients.start(&[]);
        let later = text.replace("\t40", "\t140").replace("\t1000", "\t1400");
        assert_eq!(clients.count((0, 7), &Sheet::of(&later).unwrap(), false).busy, 0.25);
        // No driver has written this, or one that says nothing about its users.
        assert!(Sheet::of("pos:\t0\n").is_none() && Sheet::of("drm-driver:\ti915\n").is_none());
    }
}
