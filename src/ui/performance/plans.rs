//! How the panes stand, for every width and for each of them that somebody has made larger. Every map is put together
//! from columns of panes, because there are too many to write all of them down.

use std::sync::LazyLock;

use crate::ui::{mosaic::Plan, style};

/// The letters of the panes in the maps.
pub const PROCESSOR: char = 'c';
pub const GRAPHICS: char = 'g';
pub const VIDEO: char = 'v';
pub const MEMORY: char = 'm';
pub const DISKS: char = 'd';
pub const NETWORK: char = 'n';
pub const PROCESSES: char = 'p';
pub const PROGRAM: char = 'i';

/// All that can be made larger, in the order of their numbers on the keyboard.
pub const LARGE: [char; 7] = [PROCESSOR, GRAPHICS, VIDEO, MEMORY, DISKS, NETWORK, PROCESSES];

/// How tall a page is that all heights below are written for. Another one has the same shares.
const TALL: f64 = 860.0;
/// A device that is not the one that somebody looks at.
const SMALL: f64 = 120.0;

/// How the room is shared out from a certain width on. The processor and the processes are at the left, everything else
/// is at the right.
struct Shape {
    from: f32,
    /// Of 22 columns in all.
    left: usize,
    /// Of those at the left. Without any, the program is below the list and not beside it.
    program: usize,
    /// How tall the upper panes are.
    upper: f64,
}

/// The first one that fits is used. Below the last one there is no room for two sides.
const SHAPES: [Shape; 3] = [
    Shape { from: 1200.0, left: 16, program: 5, upper: 340.0 },
    Shape { from: 920.0, left: 15, program: 6, upper: 290.0 },
    Shape { from: 600.0, left: 15, program: 0, upper: 250.0 },
];
const COLUMNS: usize = 22;

/// Panes below each other: a row of letters, and how tall it is. Those without a height take what they need.
type Stack = Vec<(String, f64)>;

/// The maps for one state of the page.
pub fn plans(large: Option<char>, has_graphics: bool) -> &'static [Plan] {
    type Known = Vec<((Option<char>, bool), Vec<Plan>)>;
    static ALL: LazyLock<Known> = LazyLock::new(|| {
        let states = std::iter::once(None).chain(LARGE.map(Some));
        let states = states.flat_map(|large| [(large, true), (large, false)]);
        states.map(|state| (state, build(state.0, state.1))).collect()
    });
    ALL.iter().find(|(state, _)| *state == (large, has_graphics)).map_or(&[], |(_, plans)| plans)
}

fn build(large: Option<char>, has_graphics: bool) -> Vec<Plan> {
    let plan = |from: f32, stacks: Vec<Stack>| {
        // They are made once and stay for as long as the program runs.
        let rows = weave(&stacks).into_iter().map(|row| &*row.leak()).collect::<Vec<&'static str>>();
        Plan { from, map: rows.leak() }
    };
    let wide = SHAPES.iter().map(|shape| plan(shape.from, columns(large, has_graphics, shape)));
    wide.chain([plan(0.0, vec![below(large, has_graphics)])]).collect()
}

fn columns(large: Option<char>, has_graphics: bool, shape: &Shape) -> Vec<Stack> {
    let devices: &[char] =
        if has_graphics { &[GRAPHICS, VIDEO, MEMORY, DISKS, NETWORK] } else { &[MEMORY, DISKS, NETWORK] };
    let large_device = large.filter(|large| devices.contains(large));
    // The first device is as tall as the processor beside it, and the others share the rest.
    let upper = if large == Some(PROCESSES) { 160.0 } else { shape.upper };
    let lower = (TALL - upper) / (devices.len() as f64 - 1.0) - GAP;
    let left = if large_device.is_some() { 12 } else { shape.left };
    let row = |letter: char, wide: usize| letter.to_string().repeat(wide);
    let right: Stack = match large_device {
        Some(large) => {
            // The others stand in pairs below it.
            let others: Vec<char> = devices.iter().copied().filter(|device| *device != large).collect();
            let half = (COLUMNS - left) / 2;
            let pairs: Stack = others
                .chunks(2)
                .map(|pair| (pair.iter().map(|one| row(*one, half)).collect(), SMALL))
                .collect();
            let rest = pairs.len() as f64 * (SMALL + GAP);
            [(row(large, COLUMNS - left), TALL - rest)].into_iter().chain(pairs).collect()
        }
        None => {
            let tall = |device: &char| if *device == devices[0] { upper } else { lower };
            devices.iter().map(|device| (row(*device, COLUMNS - left), tall(device))).collect()
        }
    };
    let processor = match large {
        // It ends where the second device does.
        Some(PROCESSOR) => upper + GAP + lower,
        _ if large_device.is_some() => 230.0,
        _ => upper,
    };
    let mut stack = vec![(row(PROCESSOR, left), processor)];
    let rest = TALL - processor - GAP;
    match large {
        None | Some(PROCESSOR) if shape.program > 0 => {
            let list = row(PROCESSES, left - shape.program);
            stack.push((list + &row(PROGRAM, shape.program), rest));
        }
        None => {
            stack.push((row(PROCESSES, left), rest - GAP - 236.0));
            stack.push((row(PROGRAM, left), 236.0));
        }
        _ => stack.push((row(PROCESSES, left), rest)),
    }
    vec![stack, right]
}

const GAP: f64 = style::GAP as f64;

/// Everything below each other, where there is no room for two columns. What a program is doing is a tab beside the list.
fn below(large: Option<char>, has_graphics: bool) -> Stack {
    const ROW: f64 = 95.0;
    let row = |letters: &[char]| -> (String, f64) {
        (letters.iter().flat_map(|letter| std::iter::repeat_n(*letter, 6 / letters.len())).collect(), ROW)
    };
    let upper: &[char] = if has_graphics { &[GRAPHICS, VIDEO, MEMORY] } else { &[MEMORY] };
    let lower = [DISKS, NETWORK];
    let mut stack = vec![(PROCESSOR.to_string().repeat(6), if large.is_none() { 200.0 } else { 130.0 })];
    let mut others: Vec<(String, f64)> = Vec::new();
    match large {
        None => {
            stack.extend([row(upper), row(&lower)]);
            others.push(("=".repeat(6), 0.0));
        }
        Some(PROCESSES) => others.push(("=".repeat(6), 0.0)),
        Some(PROCESSOR) => {
            stack.clear();
            others.extend([row(upper), row(&lower)]);
        }
        Some(large) => {
            let without = |all: &[char]| all.iter().copied().filter(|one| *one != large).collect::<Vec<_>>();
            others.extend(
                [without(upper), without(&lower)].iter().filter(|all| !all.is_empty()).map(|all| row(all)),
            );
        }
    }
    let used: f64 = stack.iter().chain(&others).map(with_gap).sum();
    let letter = large.filter(|large| *large != PROCESSES).unwrap_or('*');
    let main = (letter.to_string().repeat(6), TALL - used);
    // The tabs are above the list, and small devices below the large one.
    let is_above = letter == '*';
    if is_above {
        stack.append(&mut others);
    }
    stack.push(main);
    stack.append(&mut others);
    stack
}

fn with_gap((_, tall): &(String, f64)) -> f64 {
    if *tall > 0.0 { tall + GAP } else { 0.0 }
}

/// Writes down stacks that stand side by side as one map. There is a new row wherever a pane begins in one of them, and
/// the numbers say how far that is from the next one.
fn weave(stacks: &[Stack]) -> Vec<String> {
    let starts = |stack: &Stack| {
        let mut next = 0.0;
        let start = move |row: &(String, f64)| {
            let start = next;
            next += with_gap(row);
            start.round()
        };
        stack.iter().map(start).collect::<Vec<f64>>()
    };
    if let [only] = stacks {
        return only.iter().map(|row| format!("{} {}", row.0, with_gap(row))).collect();
    }
    let mut all: Vec<f64> = stacks.iter().flat_map(starts).chain([TALL + GAP]).collect();
    all.sort_by(f64::total_cmp);
    all.dedup();
    let row = |edges: &[f64]| {
        let letters = stacks.iter().map(|stack| {
            let at = starts(stack).iter().rposition(|start| *start <= edges[0]).unwrap_or(0);
            stack[at].0.as_str()
        });
        format!("{} {}", letters.collect::<String>(), edges[1] - edges[0])
    };
    all.windows(2).map(row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::mosaic::place;

    #[test]
    fn stacks_become_a_map() {
        let left = vec![("cc".to_string(), 340.0), ("pi".to_string(), 500.0)];
        let right = vec![("g".to_string(), 340.0), ("v".to_string(), 240.0), ("m".to_string(), 240.0)];
        assert_eq!(weave(&[left, right]), ["ccg 360", "piv 260", "pim 260"]);
    }

    #[test]
    fn every_pane_is_a_rectangle() {
        for large in std::iter::once(None).chain(LARGE.map(Some)) {
            for has_graphics in [true, false] {
                if !has_graphics && matches!(large, Some(GRAPHICS | VIDEO)) {
                    continue;
                }
                for plan in plans(large, has_graphics) {
                    check(plan.map, large, has_graphics);
                }
            }
        }
    }

    fn check(map: &[&str], large: Option<char>, has_graphics: bool) {
        let rows: Vec<&str> = map.iter().map(|row| row.split(' ').next().unwrap()).collect();
        assert!(rows.iter().all(|row| row.len() == rows[0].len()), "{map:?}");
        for letter in rows.concat().chars() {
            let (columns, range) = place(map, letter).unwrap();
            let is_full =
                range.clone().all(|row| rows[row][columns.clone()].chars().all(|one| one == letter));
            let count = rows.concat().matches(letter).count();
            assert!(is_full && count == columns.len() * range.len(), "{letter} in {map:?}");
        }
        let has = |letter: char| place(map, letter).is_some();
        assert!(has(PROCESSOR) || large.is_some_and(|large| large != PROCESSOR), "{map:?}");
        assert_eq!(has(GRAPHICS), has_graphics && !(large == Some(PROCESSES) && has('*')), "{map:?}");
        assert!(large.is_none_or(has) || large == Some(PROCESSES) && has('*'), "{large:?} in {map:?}");
        let sum: f64 = map.iter().map(|row| row.split_once(' ').unwrap().1.parse::<f64>().unwrap()).sum();
        assert!((sum - TALL - GAP).abs() < 0.01, "{map:?}");
    }
}
