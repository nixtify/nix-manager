//! What is different between two short texts, line by line.

/// More than this takes too long, and nobody would read it. Everything in the middle counts as different then.
const MOST: usize = 4_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Both,
    Added,
    Removed,
}

/// Every line of both texts, in the order of the new one. What is gone stands before what came instead.
pub fn compare(before: &str, after: &str) -> Vec<(Side, String)> {
    let (old, new): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let start = old.iter().zip(&new).take_while(|(old, new)| old == new).count();
    let end =
        old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(old, new)| old == new).count();
    let (gone, come) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    let mut lines: Vec<(Side, &str)> = new[..start].iter().map(|line| (Side::Both, *line)).collect();
    lines.extend(middle(gone, come));
    lines.extend(new[new.len() - end..].iter().map(|line| (Side::Both, *line)));
    lines.into_iter().map(|(side, line)| (side, line.to_string())).collect()
}

/// Keeps as many lines as possible.
fn middle<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<(Side, &'a str)> {
    let whole = |side: Side, lines: &[&'a str]| lines.iter().map(|line| (side, *line)).collect::<Vec<_>>();
    if old.len().saturating_mul(new.len()) > MOST {
        return [whole(Side::Removed, old), whole(Side::Added, new)].concat();
    }
    // How many lines the rests of both have in common, from each pair of places on.
    let width = new.len() + 1;
    let mut common = vec![0u32; (old.len() + 1) * width];
    for at in (0..old.len()).rev() {
        for to in (0..new.len()).rev() {
            common[at * width + to] = if old[at] == new[to] {
                common[(at + 1) * width + to + 1] + 1
            } else {
                common[(at + 1) * width + to].max(common[at * width + to + 1])
            };
        }
    }
    let (mut at, mut to, mut lines) = (0, 0, Vec::new());
    while at < old.len() && to < new.len() {
        if old[at] == new[to] {
            lines.push((Side::Both, new[to]));
            (at, to) = (at + 1, to + 1);
        } else if common[(at + 1) * width + to] >= common[at * width + to + 1] {
            lines.push((Side::Removed, old[at]));
            at += 1;
        } else {
            lines.push((Side::Added, new[to]));
            to += 1;
        }
    }
    lines.extend(whole(Side::Removed, &old[at..]));
    lines.extend(whole(Side::Added, &new[to..]));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(before: &str, after: &str) -> String {
        let sign = |side| match side {
            Side::Both => ' ',
            Side::Added => '+',
            Side::Removed => '-',
        };
        compare(before, after)
            .iter()
            .map(|(side, line)| format!("{}{line}", sign(*side)))
            .collect::<Vec<_>>()
            .join("|")
    }

    #[test]
    fn only_the_difference_is_marked() {
        assert_eq!(short("a\nb\nc\n", "a\nb\nc\n"), " a| b| c");
        assert_eq!(short("a\nb = true\nc\n", "a\nb = false\nc\n"), " a|-b = true|+b = false| c");
        assert_eq!(short("a\nb\nc\nd\n", "a\nc\nnew\nd\ne\n"), " a|-b| c|+new| d|+e");
        assert_eq!(short("", "a\n"), "+a");
        assert_eq!(short("a\na\n", "a\n"), " a|-a");
    }
}
