// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{Result, ensure};
use rand::{Rng, SeedableRng, seq::SliceRandom};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub type Cell = [i32; 2];
pub type Point = [f64; 2];
const DIRECTIONS: [Cell; 4] = [[0, -1], [1, 0], [0, 1], [-1, 0]];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rules {
    pub id: String,
    pub tile_m: f64,
    pub line_m: f64,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub cell: Cell,
    pub kind: Kind,
    pub rotation: usize,
    pub entry: usize,
    pub exit: usize,
    pub gap_m: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Straight,
    Corner,
    Junction,
    /// A planar T-intersection. `rotation` names the missing arm; all other
    /// arms are rendered, while `entry` and `exit` select the traversed path.
    Intersection,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Course {
    pub schema: u32,
    pub seed: u64,
    pub rules: Rules,
    pub grid: i32,
    pub route: Vec<Tile>,
}
fn neighbor(cell: Cell, port: usize) -> Cell {
    let [dx, dy] = DIRECTIONS[port];
    [cell[0] + dx, cell[1] + dy]
}
fn direction(from: Cell, to: Cell) -> usize {
    (0..4).find(|&port| neighbor(from, port) == to).unwrap()
}
impl Tile {
    fn ports(&self) -> (usize, usize) {
        let end = if self.kind == Kind::Corner { 1 } else { 2 };
        (self.rotation, (self.rotation + end) % 4)
    }

    pub fn point(&self, port: usize, size: f64) -> Point {
        let [dx, dy] = DIRECTIONS[port];
        [
            (f64::from(self.cell[0]) + 0.5 + f64::from(dx) * 0.5) * size,
            (f64::from(self.cell[1]) + 0.5 + f64::from(dy) * 0.5) * size,
        ]
    }

    pub fn path(&self, t: f64, size: f64) -> Point {
        let a = self.point(self.entry, size);
        let b = self.point(self.exit, size);
        if self.kind == Kind::Intersection {
            let center = self.center(size);
            if t < 0.5 {
                return [
                    a[0] + (center[0] - a[0]) * (t * 2.0),
                    a[1] + (center[1] - a[1]) * (t * 2.0),
                ];
            }
            return [
                center[0] + (b[0] - center[0]) * ((t - 0.5) * 2.0),
                center[1] + (b[1] - center[1]) * ((t - 0.5) * 2.0),
            ];
        }
        if self.kind != Kind::Corner {
            return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        }
        let center = self.center(size);
        // Quadratic Bézier tangents meet the tile edges perpendicularly.
        let u = 1.0 - t;
        std::array::from_fn(|i| u * u * a[i] + 2.0 * u * t * center[i] + t * t * b[i])
    }

    fn center(&self, size: f64) -> Point {
        self.cell.map(|v| (f64::from(v) + 0.5) * size)
    }

    pub fn segments(&self, size: f64) -> Vec<(Point, Point)> {
        if self.gap_m > 0.0 {
            let half = self.gap_m / (2.0 * size);
            return vec![
                (self.path(0.0, size), self.path(0.5 - half, size)),
                (self.path(0.5 + half, size), self.path(1.0, size)),
            ];
        }
        if self.kind == Kind::Intersection {
            let center = self.center(size);
            return (0..4)
                .filter(|&port| port != self.rotation)
                .map(|port| (center, self.point(port, size)))
                .collect();
        }
        let count = if self.kind == Kind::Corner { 16 } else { 1 };
        let mut segments: Vec<_> = (0..count)
            .map(|i| {
                (
                    self.path(i as f64 / count as f64, size),
                    self.path((i + 1) as f64 / count as f64, size),
                )
            })
            .collect();
        if self.kind == Kind::Junction {
            let center = self.center(size);
            let [dx, dy] = DIRECTIONS[(self.rotation + 1) % 4];
            segments.push((
                center,
                [
                    center[0] + f64::from(dx) * size * 0.3,
                    center[1] + f64::from(dy) * size * 0.3,
                ],
            ));
        }
        segments
    }

    /// Position of the direction marker used by the planar T-intersection
    /// fixtures. The 25 mm square sits just before the center and on the side
    /// of the selected turn. This is a deterministic fixture convention, not
    /// a complete encoding of every rule-diagram marker configuration.
    pub fn marker_center(&self, size: f64, marker_size: f64) -> Option<Point> {
        if self.kind != Kind::Intersection {
            return None;
        }
        let incoming = [self.entry, self.exit]
            .into_iter()
            .find(|&port| port != self.rotation)?;
        let outgoing = if incoming == self.entry {
            self.exit
        } else {
            self.entry
        };
        let forward_port = (incoming + 2) % 4;
        let turn = (outgoing + 4 - forward_port) % 4;
        let forward = [
            -f64::from(DIRECTIONS[incoming][0]),
            -f64::from(DIRECTIONS[incoming][1]),
        ];
        let side = match turn {
            // Port order is clockwise in the X-east/Y-south world frame.
            1 => [-forward[1], forward[0]],
            3 => [forward[1], -forward[0]],
            _ => return None,
        };
        let center = self.center(size);
        let before_center = size * 0.35;
        let side_offset = marker_size * 0.5 + 0.018;
        Some([
            center[0] - forward[0] * before_center + side[0] * side_offset,
            center[1] - forward[1] * before_center + side[1] * side_offset,
        ])
    }
}

impl Course {
    /// Return a small mirrored pair for rendering and geometry checks.
    ///
    /// Both courses contain an approach, a three-arm T-intersection, an exit
    /// arm and a quadratic corner. `mirrored == false` selects the east arm
    /// (the robot's left when approaching south); `true` reflects the layout
    /// and selects the west arm. The geometry is planar.
    #[allow(dead_code)] // Used by the gallery now and the fixture CLI after integration.
    pub fn mirrored_fixture(mirrored: bool) -> Self {
        const RULE_SOURCE: &str =
            "https://junior.robocup.org/wp-content/uploads/2026/11/RCJRescueLine2027-final.pdf";
        let branch_cell = if mirrored { [1, 1] } else { [3, 1] };
        let (intersection_exit, branch_entry, branch_exit) =
            if mirrored { (3, 1, 3) } else { (1, 3, 1) };
        let course = Self {
            schema: 2,
            seed: u64::from(mirrored),
            rules: Rules {
                id: "rcj-2027-flat-v1".into(),
                tile_m: 0.30,
                line_m: 0.015,
                source: RULE_SOURCE.into(),
            },
            grid: 5,
            route: vec![
                Tile {
                    cell: [2, 0],
                    kind: Kind::Straight,
                    rotation: 0,
                    entry: 0,
                    exit: 2,
                    gap_m: 0.0,
                },
                Tile {
                    cell: [2, 1],
                    kind: Kind::Intersection,
                    rotation: 2,
                    entry: 0,
                    exit: intersection_exit,
                    gap_m: 0.0,
                },
                Tile {
                    cell: branch_cell,
                    kind: Kind::Straight,
                    rotation: branch_entry,
                    entry: branch_entry,
                    exit: branch_exit,
                    gap_m: 0.0,
                },
                Tile {
                    cell: if mirrored { [0, 1] } else { [4, 1] },
                    kind: Kind::Corner,
                    rotation: if mirrored { 1 } else { 2 },
                    entry: if mirrored { 1 } else { 3 },
                    exit: 2,
                    gap_m: 0.0,
                },
            ],
        };
        debug_assert!(course.validate().is_ok());
        course
    }

    pub fn generate(seed: u64, length: usize, grid: i32, rules: Rules) -> Result<Self> {
        ensure!(
            (3..=128).contains(&grid)
                && (3..=128).contains(&length)
                && length <= (grid * grid) as usize,
            "invalid course length or grid"
        );
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        for _ in 0..512 {
            let mut cells = vec![[rng.random_range(0..grid), rng.random_range(0..grid)]];
            while cells.len() < length {
                let cell = *cells.last().unwrap();
                let mut ports = [0, 1, 2, 3];
                ports.shuffle(&mut rng);
                let next = ports.into_iter().map(|p| neighbor(cell, p)).find(|next| {
                    next.iter().all(|&v| (0..grid).contains(&v)) && !cells.contains(next)
                });
                let Some(next) = next else { break };
                cells.push(next);
            }
            if cells.len() != length {
                continue;
            }
            let mut route = Vec::new();
            for (i, &cell) in cells.iter().enumerate() {
                let previous = i.checked_sub(1).map(|j| direction(cell, cells[j]));
                let next = cells.get(i + 1).map(|&n| direction(cell, n));
                let entry = previous.unwrap_or_else(|| (next.unwrap() + 2) % 4);
                let exit = next.unwrap_or((entry + 2) % 4);
                let (kind, rotation, gap_m) = match (exit + 4 - entry) % 4 {
                    1 => (Kind::Corner, entry, 0.0),
                    3 => (Kind::Corner, exit, 0.0),
                    _ if previous.is_some() && next.is_some() => match rng.random_range(0..6) {
                        0 => (Kind::Junction, entry, 0.0),
                        1 => (Kind::Straight, entry, rules.tile_m * 0.25),
                        _ => (Kind::Straight, entry, 0.0),
                    },
                    _ => (Kind::Straight, entry, 0.0),
                };
                route.push(Tile {
                    cell,
                    kind,
                    rotation,
                    entry,
                    exit,
                    gap_m,
                });
            }
            let course = Self {
                schema: 1,
                seed,
                rules,
                grid,
                route,
            };
            course.validate()?;
            return Ok(course);
        }
        anyhow::bail!("could not fit a route for this seed; enlarge the grid or shorten the route")
    }

    pub fn validate(&self) -> Result<()> {
        let size = self.rules.tile_m;
        let width = self.rules.line_m;
        ensure!(
            (1..=2).contains(&self.schema)
                && (3..=128).contains(&self.grid)
                && (3..=128).contains(&self.route.len()),
            "invalid course schema or bounds"
        );
        ensure!(
            size.is_finite()
                && (0.05..=5.0).contains(&size)
                && width.is_finite()
                && width > 0.0
                && width < size * 0.2
                && !self.rules.id.is_empty(),
            "invalid rules"
        );
        let mut seen = HashSet::new();
        for tile in &self.route {
            ensure!(
                tile.cell.iter().all(|&v| (0..self.grid).contains(&v)) && seen.insert(tile.cell),
                "duplicate or out-of-grid tile"
            );
            ensure!(
                [tile.entry, tile.exit, tile.rotation]
                    .iter()
                    .all(|&p| p < 4),
                "invalid port"
            );
            if tile.kind == Kind::Intersection {
                ensure!(
                    self.schema >= 2
                        && tile.entry != tile.exit
                        && tile.entry != tile.rotation
                        && tile.exit != tile.rotation,
                    "intersection route must use two of its three arms"
                );
            } else {
                let ports = tile.ports();
                ensure!(
                    ports == (tile.entry, tile.exit) || ports == (tile.exit, tile.entry),
                    "tile ports do not match rotation"
                );
            }
            ensure!(
                tile.gap_m.is_finite()
                    && (0.0..=size * 0.5).contains(&tile.gap_m)
                    && (tile.gap_m == 0.0 || (tile.kind == Kind::Straight && tile.gap_m > width)),
                "invalid gap"
            );
        }
        for pair in self.route.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            ensure!(
                neighbor(a.cell, a.exit) == b.cell
                    && (a.exit + 2) % 4 == b.entry
                    && a.point(a.exit, size) == b.point(b.entry, size),
                "disconnected seam"
            );
        }
        Ok(())
    }

    // A signed turn sequence is independent of translation and global rotation.
    // Canonicalizing reflection and traversal direction keeps equivalent layouts together.
    pub fn layout_key(&self) -> Vec<u8> {
        let turns: Vec<_> = self
            .route
            .iter()
            .map(|t| ((t.exit + 4 - t.entry) % 4) as u8)
            .collect();
        let mirror: Vec<_> = turns.iter().map(|&t| 4 - t).collect();
        [
            turns.clone(),
            mirror.clone(),
            turns.into_iter().rev().collect(),
            mirror.into_iter().rev().collect(),
        ]
        .into_iter()
        .min()
        .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rotations_follow_midpoints() {
        for kind in [Kind::Straight, Kind::Corner, Kind::Junction] {
            for rotation in 0..4 {
                let mut tile = Tile {
                    cell: [1, 1],
                    kind,
                    rotation,
                    entry: 0,
                    exit: 0,
                    gap_m: 0.0,
                };
                (tile.entry, tile.exit) = tile.ports();
                assert_eq!(tile.path(0.0, 0.3), tile.point(tile.entry, 0.3));
                assert_eq!(tile.path(1.0, 0.3), tile.point(tile.exit, 0.3));
                let adjacent = Tile {
                    cell: neighbor(tile.cell, tile.exit),
                    ..tile.clone()
                };
                assert_eq!(
                    tile.point(tile.exit, 0.3),
                    adjacent.point((tile.exit + 2) % 4, 0.3)
                );
            }
        }
    }

    #[test]
    fn corners_are_continuous_across_all_rotations() {
        for rotation in 0..4 {
            let tile = Tile {
                cell: [1, 1],
                kind: Kind::Corner,
                rotation,
                entry: rotation,
                exit: (rotation + 1) % 4,
                gap_m: 0.0,
            };
            let segments = tile.segments(0.3);
            assert_eq!(segments.len(), 16);
            assert_eq!(segments[0].0, tile.point(tile.entry, 0.3));
            assert_eq!(segments.last().unwrap().1, tile.point(tile.exit, 0.3));
            for pair in segments.windows(2) {
                assert_eq!(pair[0].1, pair[1].0);
            }
        }
    }

    #[test]
    fn straight_gaps_omit_the_center_and_keep_edge_endpoints() {
        let size = 0.3;
        let gap = 0.06;
        for rotation in 0..4 {
            let tile = Tile {
                cell: [1, 1],
                kind: Kind::Straight,
                rotation,
                entry: rotation,
                exit: (rotation + 2) % 4,
                gap_m: gap,
            };
            let segments = tile.segments(size);
            assert_eq!(segments.len(), 2);
            assert_eq!(segments[0].0, tile.point(tile.entry, size));
            assert_eq!(segments[1].1, tile.point(tile.exit, size));
            let omitted = [
                segments[1].0[0] - segments[0].1[0],
                segments[1].0[1] - segments[0].1[1],
            ];
            assert!((omitted[0].hypot(omitted[1]) - gap).abs() < 1e-12);
            let entry_endpoint = tile.path(0.5 - gap / (2.0 * size), size);
            let exit_endpoint = tile.path(0.5 + gap / (2.0 * size), size);
            for (endpoint, expected) in [
                (segments[0].1, entry_endpoint),
                (segments[1].0, exit_endpoint),
            ] {
                let delta = [endpoint[0] - expected[0], endpoint[1] - expected[1]];
                assert!(delta[0].hypot(delta[1]) < 1e-12);
            }
        }
    }

    #[test]
    fn mirrored_intersection_fixtures_validate_and_reflect_route_selection() {
        let left = Course::mirrored_fixture(false);
        let right = Course::mirrored_fixture(true);
        left.validate().unwrap();
        right.validate().unwrap();
        assert_eq!(left.schema, 2);
        let mut legacy_schema = Course::mirrored_fixture(false);
        legacy_schema.schema = 1;
        assert!(legacy_schema.validate().is_err());
        assert_eq!(left.route[1].kind, Kind::Intersection);
        assert_eq!(left.route[1].entry, right.route[1].entry);
        assert_eq!(left.route[1].exit, 1);
        assert_eq!(right.route[1].exit, 3);
        assert_eq!(left.route[1].rotation, right.route[1].rotation);
        assert_eq!(left.route[2].cell[0] + right.route[2].cell[0], 4);
        assert_eq!(left.route[3].kind, Kind::Corner);
        assert_eq!(right.route[3].kind, Kind::Corner);
        assert_eq!(left.route[3].cell[0] + right.route[3].cell[0], 4);
        assert_eq!(
            left.route[1]
                .marker_center(left.rules.tile_m, 0.025)
                .unwrap()[0]
                + right.route[1]
                    .marker_center(right.rules.tile_m, 0.025)
                    .unwrap()[0],
            1.5
        );
    }

    #[test]
    fn intersection_geometry_has_three_arms_and_route_ends_at_selected_ports() {
        for mirrored in [false, true] {
            let course = Course::mirrored_fixture(mirrored);
            let intersection = &course.route[1];
            let segments = intersection.segments(course.rules.tile_m);
            assert_eq!(segments.len(), 3);
            assert!(segments.iter().any(|&(a, b)| {
                a == intersection.center(course.rules.tile_m)
                    && b == intersection.point(intersection.entry, course.rules.tile_m)
            }));
            assert!(
                intersection.path(0.0, course.rules.tile_m)
                    == intersection.point(intersection.entry, course.rules.tile_m)
            );
            assert!(
                intersection.path(1.0, course.rules.tile_m)
                    == intersection.point(intersection.exit, course.rules.tile_m)
            );
            assert_eq!(course.route[3].segments(course.rules.tile_m).len(), 16);
        }
    }

    #[test]
    fn generated_routes_are_repeatable_and_disconnected_ones_fail() {
        for seed in 0..64 {
            let rules: Rules =
                serde_json::from_str(include_str!("../configs/rules/rcj-2027.json")).unwrap();
            let mut course = Course::generate(seed, 12, 8, rules.clone()).unwrap();
            assert_eq!(course, Course::generate(seed, 12, 8, rules).unwrap());
            course.route.swap(0, 1);
            assert!(course.validate().is_err());
        }
    }
}
