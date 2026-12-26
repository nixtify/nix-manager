//! The largest of very many things, as a list that people can read while more of them come.

use std::{
    cmp::Reverse,
    time::{Duration, Instant},
};

use crate::engine::live::{Item, ItemKind};

/// Between two that push out a smaller one.
const PAUSE: Duration = Duration::from_millis(280);

#[derive(Default)]
pub struct Ranking {
    rows: Vec<usize>,
    last: Option<Instant>,
}

impl Ranking {
    /// The numbers of the items for so many rows, the largest first. Free rows are taken at once. After that, only one
    /// comes in at a time, the largest that is missing.
    pub fn follow(&mut self, items: &[Item], count: usize, now: Instant) -> &[usize] {
        let size = |at: &usize| (Reverse(items.get(*at).map_or(0, |item| item.size)), *at);
        self.rows.truncate(count);
        let is_due = self.last.is_none_or(|last| now - last >= PAUSE);
        let most = (count - self.rows.len()).max(usize::from(is_due));
        let best = largest(items, count);
        let missing = best.into_iter().filter(|at| !self.rows.contains(at));
        let new: Vec<usize> = missing.take(most).collect();
        if !new.is_empty() {
            self.last = Some(now);
        }
        self.rows.extend(new);
        self.rows.sort_by_key(size);
        self.rows.truncate(count);
        &self.rows
    }
}

fn largest(items: &[Item], count: usize) -> Vec<usize> {
    let size = |at: &usize| (Reverse(items[*at].size), *at);
    let mut gone: Vec<usize> = (0..items.len()).filter(|at| items[*at].kind == ItemKind::Delete).collect();
    if gone.len() > count {
        gone.select_nth_unstable_by_key(count, size);
        gone.truncate(count);
    }
    gone.sort_by_key(size);
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(sizes: &[u64]) -> Vec<Item> {
        let item = |size: &u64| Item { size: *size, kind: ItemKind::Delete, ..Item::default() };
        sizes.iter().map(item).collect()
    }

    #[test]
    fn the_largest_come_first() {
        let items = items(&[5, 700, 90, 1]);
        assert_eq!((largest(&items, 2), largest(&items, 9)), (vec![1, 2], vec![1, 2, 0, 3]));
    }

    #[test]
    fn only_one_comes_in_at_a_time() {
        let (start, mut ranking) = (Instant::now(), Ranking::default());
        let few = items(&[5, 700, 90]);
        assert_eq!(ranking.follow(&few, 3, start), [1, 2, 0]);
        let more = items(&[5, 700, 90, 300, 800, 60]);
        assert_eq!(ranking.follow(&more, 3, start + PAUSE / 2), [1, 2, 0]);
        assert_eq!(ranking.follow(&more, 3, start + PAUSE), [4, 1, 2]);
        assert_eq!(ranking.follow(&more, 3, start + PAUSE), [4, 1, 2]);
        assert_eq!(ranking.follow(&more, 3, start + PAUSE * 2), [4, 1, 3]);
        assert_eq!(ranking.follow(&more, 3, start + PAUSE * 9), [4, 1, 3]);
        assert_eq!(ranking.follow(&more, 2, start + PAUSE * 10), [4, 1]);
    }
}
