//! What the logo does at rest. Now and then something falls into it as into water: a ring runs out from there, pieces
//! look for their place where it passes, and a few at the edge come loose, drift away and find back.

use std::f64::consts::PI;

use super::{
    noise,
    shape::{Piece, REACH},
};

/// How fast a ring runs and how wide it is, in heights of a triangle of the grid.
const SPEED: f64 = 15.0;
const WIDE: f64 = 9.0;
/// How far a ring gets, and the large one that runs through the whole logo.
const SMALL: f64 = 13.0;
const LARGE: f64 = REACH.0;
/// How many pieces come loose, and how many of them if it is a large ring.
const LOOSE: (usize, usize) = (4, 9);
/// How long they are away, in seconds, and how far they get.
const AWAY: f64 = 2.0;
const DRIFT: (f64, f64) = (2.5, 6.0);
/// So many pieces are tried until enough are found that have room beside them.
const TRIES: usize = 90;

pub struct Ripple {
    middle: (f64, f64),
    start: f64,
    reach: f64,
    loose: Vec<Loose>,
}

/// Where the ring is right now, and how dark it is in its middle.
pub struct Ring {
    pub middle: (f64, f64),
    pub from: f64,
    pub to: f64,
    pub depth: f64,
}

/// A piece that is away from its place for a moment.
struct Loose {
    piece: usize,
    since: f64,
    way: (f64, f64),
}

impl Ripple {
    /// The next one of its own accord: most are small and begin at any piece, some run through everything.
    pub fn any(pieces: &[Piece], now: f64) -> Self {
        let turn = (now * 1000.0) as usize;
        if noise(turn, 11).is_multiple_of(4) {
            return Self::new(pieces, (0.0, 0.0), (LARGE, LOOSE.1), now);
        }
        let from = pieces.get(noise(turn, 12) as usize % pieces.len().max(1));
        Self::at(pieces, from.map_or((0.0, 0.0), |piece| (piece.x, piece.y)), now)
    }

    /// A small one from this point.
    pub fn at(pieces: &[Piece], middle: (f64, f64), now: f64) -> Self {
        Self::new(pieces, middle, (SMALL, LOOSE.0), now)
    }

    fn new(pieces: &[Piece], middle: (f64, f64), (reach, count): (f64, usize), now: f64) -> Self {
        let turn = (now * 1000.0) as usize;
        // It begins where the first piece is, or nothing would happen for a while in the gaps of the logo.
        let near = pieces.iter().map(|piece| (piece.x - middle.0).hypot(piece.y - middle.1)).reduce(f64::min);
        let near = near.unwrap_or_default();
        let (start, reach) = (now - near / SPEED, (near + reach).min(LARGE));
        let mut loose: Vec<Loose> = Vec::new();
        for at in 0..TRIES {
            let index = noise(at, turn) as usize % pieces.len().max(1);
            let Some(piece) = pieces.get(index).filter(|_| loose.len() < count) else { break };
            let away = (piece.x - middle.0, piece.y - middle.1);
            let far = away.0.hypot(away.1);
            if far < 1.0 || far > reach || loose.iter().any(|one| one.piece == index) {
                continue;
            }
            let part = f64::from(noise(index, turn) % 100) / 100.0;
            let way = DRIFT.0 + (DRIFT.1 - DRIFT.0) * part;
            let way = (away.0 / far * way, away.1 / far * way);
            if has_room(pieces, piece, way) {
                loose.push(Loose { piece: index, since: start + far / SPEED, way });
            }
        }
        Self { middle, start, reach, loose }
    }

    /// When everything is in its place again.
    pub fn end(&self) -> f64 {
        let last = self.loose.iter().map(|one| one.since + AWAY).fold(0.0, f64::max);
        last.max(self.start + (self.reach + WIDE) / SPEED)
    }

    /// How much a point feels of the ring, from 0 to 1.
    pub fn at_point(&self, (x, y): (f64, f64), now: f64) -> f64 {
        let far = (x - self.middle.0).hypot(y - self.middle.1);
        let behind = (now - self.start) * SPEED - far;
        if far > self.reach || !(0.0..WIDE).contains(&behind) {
            return 0.0;
        }
        (behind / WIDE * PI).sin() * self.strength(far)
    }

    /// The ring as a whole, for a logo that is drawn without its pieces.
    pub fn ring(&self, now: f64) -> Option<Ring> {
        let to = (now - self.start) * SPEED;
        let from = (to - WIDE).max(0.0);
        (from < self.reach).then(|| Ring {
            middle: self.middle,
            from,
            to,
            depth: self.strength(to.min(self.reach)),
        })
    }

    /// It gets fainter on its way.
    fn strength(&self, far: f64) -> f64 {
        1.0 - 0.6 * far / self.reach
    }

    /// The pieces that are away from their place right now, and how far.
    pub fn adrift(&self, now: f64) -> impl Iterator<Item = (usize, (f64, f64))> {
        self.loose.iter().filter_map(move |one| {
            let away = drift((now - one.since) / AWAY)?;
            Some((one.piece, (one.way.0 * away, one.way.1 * away)))
        })
    }
}

/// Away and a little slower back, from 0 to 1. It begins and ends without a jerk.
fn drift(part: f64) -> Option<f64> {
    (0.0..1.0).contains(&part).then(|| (part.powf(0.8) * PI).sin().powi(2))
}

/// Whether a piece meets no other one on its way.
fn has_room(pieces: &[Piece], piece: &Piece, way: (f64, f64)) -> bool {
    let long = way.0.hypot(way.1);
    let clear = |far: f64| {
        let (x, y) = (piece.x + way.0 / long * far, piece.y + way.1 / long * far);
        pieces.iter().all(|other| (other.x - x).hypot(other.y - y) > piece.size)
    };
    // Its closest neighbours are nearer than its own size.
    (1..).map(|step| f64::from(step) * piece.size * 1.6).take_while(|far| *far <= long).all(clear)
        && long > piece.size * 1.6
}

#[cfg(test)]
mod tests {
    use super::{super::shape::pixels, *};

    #[test]
    fn everything_finds_back() {
        let pieces = pixels(1);
        for turn in 0..60 {
            let start = f64::from(turn) * 3.7;
            let ripple = Ripple::any(&pieces, start);
            let feels = |now: f64| pieces.iter().any(|one| ripple.at_point((one.x, one.y), now) > 0.0);
            let after = ripple.end() + 0.001;
            assert!(feels(start + 0.05) && !feels(after));
            assert_eq!(ripple.adrift(after).count(), 0);
            assert!(ripple.end() - start < 6.0);
        }
    }

    #[test]
    fn loose_pieces_go_where_nothing_is() {
        let pieces = pixels(1);
        let ripple = Ripple::new(&pieces, (0.0, 0.0), (LARGE, LOOSE.1), 5.0);
        assert!(ripple.loose.len() > 3, "{}", ripple.loose.len());
        for one in &ripple.loose {
            let piece = &pieces[one.piece];
            let goal = (piece.x + one.way.0 * 0.9, piece.y + one.way.1 * 0.9);
            assert!(pieces.iter().all(|other| (other.x - goal.0).hypot(other.y - goal.1) > 0.8));
        }
    }

    #[test]
    fn a_ring_passes() {
        let ripple = Ripple::new(&[], (2.0, 0.0), (SMALL, 0), 1.0);
        let feels = |seconds: f64| ripple.at_point((8.0, 0.0), 1.0 + seconds);
        assert_eq!((feels(0.0), feels(6.0 / SPEED), feels(2.0)), (0.0, 0.0, 0.0));
        assert!(feels((6.0 + WIDE / 2.0) / SPEED) > 0.6);
        assert_eq!(ripple.at_point((40.0, 0.0), 3.0), 0.0);
    }
}
