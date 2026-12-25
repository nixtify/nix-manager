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

/// The widths from which there is room for three columns, and for two.
const WIDE: f32 = 1000.0;
const TWO: f32 = 600.0;
/// How tall a page is that all heights below are written for. Another one has the same shares.
const TALL: f64 = 860.0;
/// A device that is not the one that somebody looks at.
const SMALL: f64 = 80.0;

/// Panes below each other: a row of letters, and how tall it is.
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
    vec![
        plan(WIDE, columns(large, has_graphics, true)),
        plan(TWO, columns(large, has_graphics, false)),
        plan(0.0, vec![below(large, has_graphics)]),
    ]
}

/// The processor and the processes at the left, everything else at the right.
fn columns(large: Option<char>, has_graphics: bool, is_wide: bool) -> Vec<Stack> {
    let devices: &[char] =
        if has_graphics { &[GRAPHICS, VIDEO, MEMORY, DISKS, NETWORK] } else { &[MEMORY, DISKS, NETWORK] };
    let is_device = |large: &char| devices.contains(large);
    // The first device is as tall as the processor beside it, and the others share the rest.
    let upper = match large {
        Some(PROCESSES) => 160.0,
        _ if is_wide => 340.0,
        _ => 250.0,
    };
    let rest = devices.len() as f64 - 1.0;
    let lower = (TALL - upper) / rest - GAP;
    let device = |letter: &char| match large.filter(is_device) {
        Some(large) if large == *letter => TALL - rest * (SMALL + GAP),
        Some(_) => SMALL,
        None if *letter == devices[0] => upper,
        None => lower,
    };
    let wide = match large.filter(is_device) {
        Some(_) => (12, 10),
        None if is_wide => (16, 6),
        None => (15, 7),
    };
    let row = |letter: char, wide: usize| letter.to_string().repeat(wide);
    let right = devices.iter().map(|letter| (row(*letter, wide.1), device(letter))).collect();
    let processor = match large {
        // It ends where the second device does.
        Some(PROCESSOR) => upper + GAP + lower,
        Some(large) if is_device(&large) => 230.0,
        _ => upper,
    };
    let mut left = vec![(row(PROCESSOR, wide.0), processor)];
    let rest = TALL - processor - GAP;
    match large {
        None | Some(PROCESSOR) if is_wide => {
            left.push((row(PROCESSES, wide.0 - 5) + &row(PROGRAM, 5), rest));
        }
        None => {
            left.push((row(PROCESSES, wide.0), rest - GAP - 236.0));
            left.push((row(PROGRAM, wide.0), 236.0));
        }
        _ => left.push((row(PROCESSES, wide.0), rest)),
    }
    vec![left, right]
}

const GAP: f64 = style::GAP as f64;

/// Everything below each other, where there is no room for two columns. What a program is doing is a tab beside the list.
fn below(large: Option<char>, has_graphics: bool) -> Stack {
    const ROW: f64 = 95.0;
    const TABS: f64 = 36.0;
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
            others.push(("=".repeat(6), TABS));
        }
        Some(PROCESSES) => others.push(("=".repeat(6), TABS)),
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
    let used: f64 = stack.iter().chain(&others).map(|(_, tall)| tall + GAP).sum();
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

/// Writes down stacks that stand side by side as one map. There is a new row wherever a pane begins in one of them.
fn weave(stacks: &[Stack]) -> Vec<String> {
    let starts = |stack: &Stack| {
        let mut next = 0.0;
        let start = move |(_, tall): &(String, f64)| {
            let start = next;
            next += tall + GAP;
            start.round()
        };
        stack.iter().map(start).collect::<Vec<f64>>()
    };
    let mut all: Vec<f64> = stacks.iter().flat_map(starts).chain([TALL + GAP]).collect();
    all.sort_by(f64::total_cmp);
    all.dedup();
    let row = |edges: &[f64]| {
        let letters = stacks.iter().map(|stack| {
            let at = starts(stack).iter().rposition(|start| *start <= edges[0]).unwrap_or(0);
            stack[at].0.as_str()
        });
        format!("{} {}", letters.collect::<String>(), (edges[1] - edges[0] - GAP).max(0.0))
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
        assert_eq!(weave(&[left, right]), ["ccg 340", "piv 240", "pim 240"]);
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
        // The heights and the gaps between them are as tall as the page.
        let sum: f64 = map.iter().map(|row| row.split_once(' ').unwrap().1.parse::<f64>().unwrap()).sum();
        let gaps = GAP * (map.len() as f64 - 1.0);
        assert!((sum + gaps - TALL).abs() < 0.01, "{map:?}");
    }
}
