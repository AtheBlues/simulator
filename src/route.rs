// SPDX-License-Identifier: AGPL-3.0-only
use crate::track::{Course, Point};

struct PathSample {
    point: Point,
    distance: f64,
}

pub struct Route {
    samples: Vec<PathSample>,
    pub progress: f64,
}

impl Route {
    pub fn new(course: &Course) -> Self {
        let size = course.rules.tile_m;
        let mut samples = vec![PathSample {
            point: course.route[0].path(0.0, size),
            distance: 0.0,
        }];
        for tile in &course.route {
            for i in 1..=64 {
                let point = tile.path(f64::from(i) / 64.0, size);
                let last = samples.last().unwrap();
                samples.push(PathSample {
                    point,
                    distance: last.distance + norm(delta(point, last.point)),
                });
            }
        }
        Self {
            samples,
            progress: 0.0,
        }
    }

    pub fn length(&self) -> f64 {
        self.samples.last().unwrap().distance
    }

    pub fn initialize(&mut self, position: Point) -> f64 {
        // Spawn is defined on the first tile. Project over that tile only so
        // a nearby later section cannot move the cursor forward at startup.
        let mut best = (f64::INFINITY, self.progress);
        for pair in self.samples[..=64].windows(2) {
            let [a, b] = pair else { unreachable!() };
            let segment = delta(b.point, a.point);
            let relative = delta(position, a.point);
            let t = (dot(segment, relative) / dot(segment, segment)).clamp(0.0, 1.0);
            let error = norm(std::array::from_fn(|i| relative[i] - t * segment[i]));
            if error < best.0 {
                best = (error, a.distance + t * (b.distance - a.distance));
            }
        }
        if best.0 <= 0.06 {
            self.progress = best.1;
        }
        best.0
    }

    pub fn measure(&mut self, position: Point) -> f64 {
        // Restrict projection to neighboring route segments so a nearby parallel
        // or folded section cannot jump the completion cursor.
        let start = self
            .samples
            .partition_point(|p| p.distance < self.progress - 0.12);
        let end = self
            .samples
            .partition_point(|p| p.distance <= self.progress + 0.09);
        let mut best = (f64::INFINITY, self.progress);
        for pair in self.samples[start.saturating_sub(1)..end].windows(2) {
            let [a, b] = pair else { unreachable!() };
            let segment = delta(b.point, a.point);
            let relative = delta(position, a.point);
            let t = (dot(segment, relative) / dot(segment, segment)).clamp(0.0, 1.0);
            let error = norm(std::array::from_fn(|i| relative[i] - t * segment[i]));
            if error < best.0 {
                best = (error, a.distance + t * (b.distance - a.distance));
            }
        }
        // Freeze progress during a departure so a path off the course cannot
        // accumulate traversal credit.
        if best.0 <= 0.06 {
            self.progress = self.progress.max(best.1);
        }
        best.0
    }

    pub fn finished(&self, cross_track: f64) -> bool {
        self.progress >= self.length() - 0.045 && cross_track <= 0.045
    }

    pub fn lookahead(&self, distance: f64) -> Point {
        let index = self
            .samples
            .partition_point(|p| p.distance < self.progress + distance);
        self.samples[index.min(self.samples.len() - 1)].point
    }
}

pub fn delta(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn norm(p: Point) -> f64 {
    p[0].hypot(p[1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::{Kind, Rules};

    fn course(source: &str) -> Course {
        let course: Course = serde_json::from_str(source).unwrap();
        course.validate().unwrap();
        course
    }

    #[test]
    fn extended_mirrors_reach_the_full_exit_curve_and_finish() {
        let left = course(include_str!("../fixtures/worlds-v1/extended-t-left.json"));
        let right = course(include_str!("../fixtures/worlds-v1/extended-t-right.json"));
        assert_eq!(left.layout_key(), right.layout_key());
        for course in [&left, &right] {
            let size = course.rules.tile_m;
            let tiles = &course.route;
            assert_eq!(tiles[2].kind, Kind::Intersection);
            assert!(tiles[2].marker_center(&course.rules, 0.025).is_some());
            assert!(tiles[3..5].iter().all(|tile| tile.kind == Kind::Straight));
            assert_eq!(tiles[5].kind, Kind::Corner);
            let mut metric = Route::new(course);
            metric.initialize(tiles[0].path(0.25, size));
            for (index, tile) in tiles.iter().enumerate() {
                for sample in if index == 0 { 16..=64 } else { 0..=64 } {
                    let distance = metric.measure(tile.path(f64::from(sample) / 64.0, size));
                    assert!(distance < 1e-10);
                    if index <= 5 {
                        assert!(!metric.finished(distance));
                    }
                }
            }
            assert!(metric.finished(0.0));
            assert!((metric.progress - metric.length()).abs() < 1e-10);
        }
        let edge = f64::from(left.grid) * left.rules.tile_m;
        for (lhs, rhs) in left.route.iter().zip(&right.route) {
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let [x, y] = lhs.path(t, left.rules.tile_m);
                let [reflected_x, reflected_y] = rhs.path(t, right.rules.tile_m);
                assert!((x + reflected_x - edge).abs() < 1e-10);
                assert!((y - reflected_y).abs() < 1e-10);
            }
        }
    }

    #[test]
    fn gap_and_unmarked_junctions_have_the_expected_visible_ink() {
        let course = course(include_str!(
            "../fixtures/worlds-v1/unmarked-junctions-gap.json"
        ));
        let scene = crate::render::Scene::new(&course);
        let size = course.rules.tile_m;
        for i in [1, 3] {
            let junction = &course.route[i];
            assert_eq!(junction.kind, Kind::Intersection);
            assert_eq!(junction.segments(size).len(), 3);
            assert_eq!(junction.marker_center(&course.rules, 0.025), None);
        }
        let gap = &course.route[2];
        assert_eq!(gap.gap_m, 0.075);
        assert_eq!(scene.surface(gap.path(0.5, size)), (true, false));
        assert_eq!(scene.surface(gap.path(0.2, size)), (true, true));
        assert_eq!(scene.surface(gap.path(0.8, size)), (true, true));
    }

    #[test]
    fn generated_worlds_are_reproducible_distinct_groups() {
        let rules: Rules =
            serde_json::from_str(include_str!("../configs/rules/rcj-2027.json")).unwrap();
        for (seed, canonical_turns) in [
            (42, "211221131232"),
            (137, "211231222312"),
            (2027, "211331123232"),
            (4096, "213113122222"),
            (9001, "212113221212"),
        ] {
            let generate = || Course::generate(seed, 12, 8, rules.clone()).unwrap();
            let world = generate();
            world.validate().unwrap();
            let turns: String = world
                .layout_key()
                .into_iter()
                .map(|turn| char::from(b'0' + turn))
                .collect();
            assert_eq!(turns, canonical_turns, "canonical layout for seed {seed}");
            assert_eq!(
                serde_json::to_vec(&world).unwrap(),
                serde_json::to_vec(&generate()).unwrap()
            );
        }
    }
}
