//! The shape of the logo of NixOS, and the pieces that it can be made of.

use std::f64::consts::TAU;

use gtk::cairo::Context;

use super::Fill;

/// One lambda of the logo on a grid of triangles, seen from the middle of the logo: half a side of a triangle to the
/// right, and the height of one down. The corners of the real logo are on this grid, so its edges stay straight.
const LAMBDA: [(i32, i32); 9] =
    [(-21, 1), (5, 27), (-7, 27), (-14, 20), (-21, 27), (-27, 27), (-30, 24), (-20, 14), (-27, 7)];
/// How far the logo reaches to the side and down, in heights of a triangle.
pub const REACH: (f64, f64) = (31.2, 27.0);
/// This many neighbours in one lambda come before the next lambda has its turn.
const NEIGHBOURS: usize = 6;
/// Side of a pixel, in heights of a triangle.
const PIXEL: f64 = 1.5;

/// One piece of the logo.
#[derive(Clone, Copy, Debug, Default)]
pub struct Piece {
    /// Its middle, in heights of a triangle of the grid.
    pub x: f64,
    pub y: f64,
    /// From the middle to a corner.
    pub size: f64,
    pub points_down: bool,
    /// Every other lambda has another color, as in the real logo.
    pub is_second: bool,
    /// How much of it lies inside the logo.
    pub cover: f32,
    /// Where it is among the letters.
    pub row: usize,
    pub column: usize,
    pub letter: u8,
    pub fill: Fill,
    pub since: f64,
}

/// The corners of something that is drawn.
pub type Shape = Vec<(f64, f64)>;

impl Piece {
    pub fn triangle(&self, part: f64) -> Shape {
        let size = self.size * part;
        let (side, tip) = (size * 0.75_f64.sqrt(), if self.points_down { size } else { -size });
        let base = self.y - tip / 2.0;
        vec![(self.x, self.y + tip), (self.x + side, base), (self.x - side, base)]
    }

    pub fn square(&self, part: f64) -> Shape {
        let half = self.size * part * 0.5_f64.sqrt();
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, y)| (self.x + x * half, self.y + y * half))
            .to_vec()
    }
}

pub fn polygon(
    picture: &Context,
    corners: impl Iterator<Item = (f64, f64)>,
    place: impl Fn(f64, f64) -> (f64, f64),
) {
    for (number, (x, y)) in corners.enumerate() {
        let (x, y) = place(x, y);
        if number == 0 { picture.move_to(x, y) } else { picture.line_to(x, y) }
    }
    picture.close_path();
}

/// Three of the six lambdas.
pub fn outline(picture: &Context, second: bool, place: impl Fn(f64, f64) -> (f64, f64)) {
    for arm in (0..6).filter(|arm| (arm % 2 == 1) == second) {
        let corners = LAMBDA.iter().map(|&(x, y)| turned(f64::from(x) / 3.0_f64.sqrt(), f64::from(y), arm));
        polygon(picture, corners, &place);
    }
}

/// Adds the logo as a small icon to a square with this side.
pub fn icon(picture: &Context, side: f64) {
    let step = side / 2.0 / REACH.0;
    for second in [false, true] {
        outline(picture, second, |x, y| (side / 2.0 + x * step, side / 2.0 + y * step));
    }
}

/// Turned by some sixths of a circle.
fn turned(x: f64, y: f64, sixths: u32) -> (f64, f64) {
    let (sine, cosine) = (f64::from(sixths) * TAU / 6.0).sin_cos();
    (x * cosine - y * sine, x * sine + y * cosine)
}

/// Whether a point lies inside the first lambda, whose corners are given.
fn is_inside(corners: &[(f64, f64)], x: f64, y: f64) -> bool {
    let next = corners.iter().cycle().skip(1);
    let crossings = corners
        .iter()
        .zip(next)
        .filter(|((ax, ay), (bx, by))| (*ay > y) != (*by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax);
    crossings.count() % 2 == 1
}

/// Puts the pieces of all lambdas in order: from the inside to the outside, a few neighbours at a time.
fn in_order(mut arms: [Vec<Piece>; 6]) -> Vec<Piece> {
    for arm in &mut arms {
        arm.sort_by(|one, other| one.x.hypot(one.y).total_cmp(&other.x.hypot(other.y)));
    }
    let longest = arms.iter().map(Vec::len).max().unwrap_or(0);
    let mut all = Vec::new();
    for start in (0..longest).step_by(NEIGHBOURS) {
        for arm in &arms {
            all.extend(arm.iter().skip(start).take(NEIGHBOURS));
        }
    }
    all
}

/// The triangles of the logo, each one of the grid split along its sides into this many parts.
pub fn triangles(parts: usize) -> Vec<Piece> {
    let corners = LAMBDA.map(|(x, y)| (f64::from(x * parts as i32), f64::from(y * parts as i32)));
    let mut arms: [Vec<Piece>; 6] = Default::default();
    for row in 0..27 * parts as i32 {
        for column in -30 * parts as i32..=5 * parts as i32 {
            // They point up and down in turns.
            let points_down = (row + column).rem_euclid(2) == 1;
            let (x, y) = (f64::from(column), f64::from(row) + if points_down { 1.0 } else { 2.0 } / 3.0);
            if !is_inside(&corners, x, y) {
                continue;
            }
            let (x, y) = (x / 3.0_f64.sqrt() / parts as f64, y / parts as f64);
            for (arm, pieces) in arms.iter_mut().enumerate() {
                let ((x, y), is_second) = (turned(x, y, arm as u32), arm % 2 == 1);
                let size = 2.0 / 3.0 / parts as f64;
                let points_down = points_down != is_second;
                pieces.push(Piece { x, y, size, points_down, is_second, cover: 1.0, ..Piece::default() });
            }
        }
    }
    in_order(arms)
}

pub fn pixels(parts: usize) -> Vec<Piece> {
    let side = PIXEL / parts as f64;
    let count = |reach: f64| (reach * 2.0 / side).ceil() as usize;
    let mut pieces = raster((count(REACH.0), count(REACH.1)), (side, side), 0.5);
    pieces.iter_mut().for_each(|piece| piece.cover = 1.0);
    pieces
}

/// The fields of a table that lie on the logo by at least the given part.
pub fn raster((columns, rows): (usize, usize), (wide, tall): (f64, f64), least: f32) -> Vec<Piece> {
    const FINE: usize = 5;
    let corners = LAMBDA.map(|(x, y)| (f64::from(x) / 3.0_f64.sqrt(), f64::from(y)));
    let mut arms: [Vec<Piece>; 6] = Default::default();
    for row in 0..rows {
        for column in 0..columns {
            let at = |index: usize, count: usize, side: f64| (index as f64 + 0.5 - count as f64 / 2.0) * side;
            let (x, y) = (at(column, columns, wide), at(row, rows, tall));
            let covers = [0, 1, 2, 3, 4, 5].map(|arm: u32| {
                let points = (0..FINE * FINE).filter(|point| {
                    let (dx, dy) = (at(point % FINE, FINE, wide), at(point / FINE, FINE, tall));
                    // Turned back to the first lambda.
                    let (x, y) = turned(x + dx / FINE as f64, y + dy / FINE as f64, 6 - arm);
                    is_inside(&corners, x, y)
                });
                points.count()
            });
            let (arm, most) =
                covers.iter().copied().enumerate().max_by_key(|(_, count)| *count).unwrap_or_default();
            // Where two lambdas meet, a field belongs to the one that has more of it.
            let cover = covers.iter().sum::<usize>() as f32 / (FINE * FINE) as f32;
            if most > 0 && cover >= least {
                let size = wide.hypot(tall) / 2.0;
                let is_second = arm % 2 == 1;
                arms[arm].push(Piece { x, y, size, is_second, cover, row, column, ..Piece::default() });
            }
        }
    }
    in_order(arms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_fill_the_logo() {
        for parts in [1, 2, 3] {
            let all = triangles(parts);
            assert_eq!(all.len(), 6 * 387 * parts * parts);
            // It is the same all around.
            let (x, y) = all.iter().fold((0.0, 0.0), |sum, one| (sum.0 + one.x, sum.1 + one.y));
            assert!(x.abs() < 1e-6 && y.abs() < 1e-6);
            assert!(all.iter().all(|one| one.x.abs() < REACH.0 && one.y.abs() < REACH.1));
            // Pixels cover the same area as triangles.
            let area = pixels(parts).len() as f64 * (PIXEL / parts as f64).powi(2);
            assert!((area / (6.0 * 387.0 / 3.0_f64.sqrt()) - 1.0).abs() < 0.04, "{area}");
        }
    }
}
