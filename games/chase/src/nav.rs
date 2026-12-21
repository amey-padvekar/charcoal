//! Where a runner can go in an arena, for the CPU player: a grid of cells
//! with walking steps between neighbours and parkour links over obstacles.
//! Vaults and climbs start by themselves when a runner runs at an obstacle
//! (docs/MOVES.md), so a link is followed by running straight along it.

use charcoal_math::Vec3;
use charcoal_physics::StaticWorld;

use crate::arena::{Arena, ArenaError};
use crate::runner::CAPSULE;

/// Cell side in metres.
const CELL: f32 = 0.5;
/// Largest height change a runner walks over between cells (ramps).
const STEP: f32 = 0.45;
/// Tallest obstacle a link goes over: `climb_max_height` in tuning.
const CLIMB: f32 = 1.6;
/// Longest link, in cells.
const LINK: i32 = 6;
/// Room a link that points out of the arena leaves to the edge, in metres.
const RUN_OUT: f32 = 2.0;
/// Costs: a straight step, a diagonal one, and what a link takes on top of
/// its length. A step is about 1/15 s of sprinting, so these are times too.
pub const COST_STEP: u32 = 10;
const COST_DIAGONAL: u32 = 14;
const COST_DROP: u32 = 10;
const COST_VAULT: u32 = 40;
const COST_CLIMB: u32 = 80;
/// Cost of a cell that cannot be reached.
pub const UNREACHED: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Edge {
    to: u16,
    cost: u8,
    link: bool,
}

pub struct Nav {
    world: StaticWorld,
    side: i32,
    half: f32,
    /// Standing height of each cell; `None` where a runner cannot stand.
    cells: Vec<Option<f32>>,
    edges: Vec<Vec<Edge>>,
}

/// Costs from one cell to all others, and how to get there.
pub struct Routes {
    pub cost: Vec<u32>,
    from: Vec<u16>,
}

impl Routes {
    /// The first cell past `cost` on the way to `cell` (or `cell` itself).
    pub fn passes(&self, mut cell: usize, cost: u32) -> usize {
        while self.cost[usize::from(self.from[cell])] >= cost && self.cost[cell] > cost {
            cell = usize::from(self.from[cell]);
        }
        cell
    }
}

impl Nav {
    pub fn new(arena: &Arena) -> Result<Self, ArenaError> {
        let half = arena.bounds_half;
        let side = (2.0 * half / CELL) as i32;
        let mut nav = Nav {
            world: arena.world()?,
            side,
            half,
            cells: Vec::new(),
            edges: Vec::new(),
        };
        nav.cells = (0..side * side)
            .map(|i| nav.standing(i % side, i / side))
            .collect();
        nav.edges = (0..side * side)
            .map(|i| nav.edges_from(i % side, i / side))
            .collect();
        Ok(nav)
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    fn flat(&self, x: i32, z: i32) -> Vec3 {
        let at = |i: i32| (i as f32 + 0.5) * CELL - self.half;
        Vec3::new(at(x), 0.0, at(z))
    }

    fn index(&self, x: i32, z: i32) -> Option<usize> {
        let inside = |i| (0..self.side).contains(&i);
        (inside(x) && inside(z)).then(|| (z * self.side + x) as usize)
    }

    fn height(&self, x: i32, z: i32) -> Option<f32> {
        self.cells[self.index(x, z)?]
    }

    /// Where a runner in this cell stands. Only meaningful for cells that
    /// can be reached.
    pub fn position(&self, cell: usize) -> Vec3 {
        let i = cell as i32;
        self.flat(i % self.side, i / self.side) + Vec3::Y * self.cells[cell].unwrap_or(0.0)
    }

    fn standing(&self, x: i32, z: i32) -> Option<f32> {
        const TOP: f32 = 20.0;
        let at = self.flat(x, z);
        let hit = self
            .world
            .cast_ray(at + Vec3::Y * TOP, Vec3::NEG_Y, TOP + 1.0)?;
        let height = TOP - hit.distance;
        // Something overhead, open below: a low bar. Go around it.
        if self
            .world
            .cast_ray(at + Vec3::Y * 0.05, Vec3::Y, TOP)
            .is_some_and(|h| h.distance > 0.01)
        {
            return None;
        }
        // Lifted a little, so a ramp under the feet is no obstacle.
        let center = at + Vec3::Y * (height + 0.1 + CAPSULE.half_height + CAPSULE.radius);
        self.world
            .capsule_penetrations(CAPSULE, center)
            .is_empty()
            .then_some(height)
    }

    fn edges_from(&self, x: i32, z: i32) -> Vec<Edge> {
        let mut out = Vec::new();
        let Some(h) = self.height(x, z) else {
            return out;
        };
        let walks = |dx: i32, dz: i32| {
            self.height(x + dx, z + dz)
                .is_some_and(|to| (to - h).abs() <= STEP)
        };
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            if walks(dx, dz) {
                let to = self.index(x + dx, z + dz).expect("walkable cell") as u16;
                out.push(Edge {
                    to,
                    cost: COST_STEP as u8,
                    link: false,
                });
            } else if let Some((to, cost)) = self.link(x, z, dx, dz, h) {
                out.push(Edge {
                    to,
                    cost: cost as u8,
                    link: true,
                });
            }
        }
        for (dx, dz) in [(1, 1), (1, -1), (-1, 1), (-1, -1)] {
            if walks(dx, dz) && walks(dx, 0) && walks(0, dz) {
                let to = self.index(x + dx, z + dz).expect("walkable cell") as u16;
                out.push(Edge {
                    to,
                    cost: COST_DIAGONAL as u8,
                    link: false,
                });
            }
        }
        out
    }

    /// The first cell to stand on straight past an obstacle or a drop, and
    /// what getting there costs.
    fn link(&self, x: i32, z: i32, dx: i32, dz: i32, h: f32) -> Option<(u16, u32)> {
        for k in 1..=LINK {
            let to = self.index(x + dx * k, z + dz * k)?;
            let Some(landing) = self.cells[to] else {
                continue;
            };
            let dir = Vec3::new(dx as f32, 0.0, dz as f32);
            // Landing at speed near the edge would carry a runner out.
            if self.flat(x, z).dot(dir) + k as f32 * CELL > self.half - RUN_OUT {
                return None;
            }
            let eye = self.flat(x, z) + Vec3::Y * (h + CLIMB + 0.05);
            let low = self.flat(x, z) + Vec3::Y * (h + 0.1);
            let reach = k as f32 * CELL;
            // Nothing too tall in the way, and what is in the way stands on
            // the floor (a bar in the air cannot be climbed).
            let clear = self.world.cast_ray(eye, dir, reach).is_none();
            let blocked_low = self.world.cast_ray(low, dir, reach).is_some();
            let drop = landing < h - STEP;
            return (landing <= h + CLIMB && clear && (blocked_low || drop)).then(|| {
                let extra = if landing > h + STEP {
                    COST_CLIMB
                } else if blocked_low {
                    COST_VAULT
                } else {
                    COST_DROP
                };
                (to as u16, COST_STEP * k as u32 + extra)
            });
        }
        None
    }

    /// The nearest cell a runner at `feet` stands on or falls toward.
    pub fn cell(&self, feet: Vec3) -> Option<usize> {
        let at = |v: f32| ((v + self.half) / CELL).floor() as i32;
        let (cx, cz) = (at(feet.x), at(feet.z));
        let mut best: Option<(f32, usize)> = None;
        for z in cz - 3..=cz + 3 {
            for x in cx - 3..=cx + 3 {
                let Some(i) = self.index(x, z) else { continue };
                let Some(h) = self.cells[i] else { continue };
                if h > feet.y + STEP {
                    continue;
                }
                let d = self.flat(x, z) - Vec3::new(feet.x, 0.0, feet.z);
                // Falling onto a lower cell beats a far one at this height.
                let score = d.length_squared() + 0.1 * (feet.y - h);
                if best.is_none_or(|(b, _)| score < b) {
                    best = Some((score, i));
                }
            }
        }
        best.map(|(_, i)| i)
    }

    /// Cheapest routes from `start`. Cells where `allowed(cell, cost)` is
    /// false are not entered.
    pub fn routes(&self, start: usize, allowed: impl Fn(usize, u32) -> bool) -> Routes {
        // Edge costs are small whole numbers, so a ring of buckets serves as
        // the queue; no ties to break differently on another machine.
        const RING: usize = 256;
        let mut buckets: Vec<Vec<u16>> = vec![Vec::new(); RING];
        let mut routes = Routes {
            cost: vec![UNREACHED; self.cells.len()],
            from: vec![0; self.cells.len()],
        };
        routes.cost[start] = 0;
        buckets[0].push(start as u16);
        let (mut waiting, mut now) = (1, 0u32);
        while waiting > 0 {
            while let Some(i) = buckets[now as usize % RING].pop() {
                waiting -= 1;
                if routes.cost[usize::from(i)] != now {
                    continue; // reached more cheaply since
                }
                for e in &self.edges[usize::from(i)] {
                    let (to, cost) = (usize::from(e.to), now + u32::from(e.cost));
                    if cost < routes.cost[to] && allowed(to, cost) {
                        routes.cost[to] = cost;
                        routes.from[to] = i;
                        buckets[cost as usize % RING].push(e.to);
                        waiting += 1;
                    }
                }
            }
            now += 1;
        }
        routes
    }

    /// Where to run next from `feet` to follow `routes` to `goal`: the
    /// farthest point ahead in a straight walk, or the far end of a link.
    pub fn next_point(&self, routes: &Routes, goal: usize, feet: Vec3) -> Vec3 {
        let mut path = vec![goal];
        let mut at = goal;
        while routes.cost[at] != 0 {
            at = usize::from(routes.from[at]);
            path.push(at);
        }
        path.reverse();
        let is_link = |a: usize, b: usize| {
            self.edges[a]
                .iter()
                .any(|e| usize::from(e.to) == b && e.link)
        };
        let mut best = self.position(path[0]);
        for (n, w) in path.windows(2).enumerate().take(16) {
            let to = self.position(w[1]);
            if is_link(w[0], w[1]) {
                // Line up with the link first, then run along it.
                let start = self.position(w[0]);
                let dir = Vec3::new(to.x - start.x, 0.0, to.z - start.z).normalize();
                let off = Vec3::new(feet.x - start.x, 0.0, feet.z - start.z);
                let aside = off - dir * off.dot(dir);
                return if n == 0 || aside.length() < 0.3 && self.walkable(feet, start) {
                    to
                } else {
                    best
                };
            }
            if n == 0 || self.walkable(feet, to) {
                best = to;
            } else {
                break;
            }
        }
        best
    }

    /// The point, or the nearest one safely inside the arena's bounds.
    pub fn inside(&self, p: Vec3) -> Vec3 {
        let limit = self.half - 2.0 * CELL;
        Vec3::new(p.x.clamp(-limit, limit), p.y, p.z.clamp(-limit, limit))
    }

    /// Keeps a runner from being carried out: near the edge it only creeps
    /// outward, too slowly to vault, and where its speed would take it over
    /// it turns back.
    pub fn keep_in(&self, feet: Vec3, velocity: Vec3, dir: Vec3) -> Vec3 {
        const EDGE: f32 = 3.0;
        const CREEP: f32 = 1.8;
        let axis = |p: f32, v: f32, d: f32| {
            let outward = v * p.signum();
            if (p + v * 0.3).abs() > self.half - CELL {
                -p.signum()
            } else if p.abs() > self.half - EDGE && outward > CREEP && d * p > 0.0 {
                0.0
            } else {
                d
            }
        };
        Vec3::new(
            axis(feet.x, velocity.x, dir.x),
            0.0,
            axis(feet.z, velocity.z, dir.z),
        )
        .clamp_length_max(1.0)
    }

    /// Whether a runner can go straight from `a` to `b` on the flat.
    pub fn walkable(&self, a: Vec3, b: Vec3) -> bool {
        if (a.y - b.y).abs() > 0.1 {
            return false;
        }
        let center = a + Vec3::Y * (0.1 + CAPSULE.half_height + CAPSULE.radius);
        if self.world.sweep_capsule(CAPSULE, center, b - a).is_some() {
            return false;
        }
        // And there is floor all the way.
        let steps = ((b - a).length() / CELL).ceil().max(1.0) as i32;
        (1..steps).all(|i| {
            let p = a.lerp(b, i as f32 / steps as f32) + Vec3::Y * 0.2;
            self.world.cast_ray(p, Vec3::NEG_Y, 0.4).is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::GREYBOX;

    #[test]
    fn greybox_routes_use_parkour_and_avoid_tall_walls() {
        let nav = Nav::new(&Arena::from_ron(GREYBOX).unwrap()).unwrap();
        let cell = |x, y, z| nav.cell(Vec3::new(x, y, z)).unwrap();
        let cost = |a: usize, b: usize| nav.routes(a, |_, _| true).cost[b];

        // Over the thin wall at (0, 0.6, 9.5) beats going round it.
        let (west, east) = (cell(-1.2, 0.0, 9.5), cell(1.2, 0.0, 9.5));
        assert!(cost(west, east) < 12 * COST_STEP, "{}", cost(west, east));
        // The 3 m wall at (10, 1.5, -3) has to be gone round.
        let (west, east) = (cell(9.0, 0.0, -3.0), cell(11.0, 0.0, -3.0));
        assert!(cost(west, east) > 12 * COST_STEP, "{}", cost(west, east));
        // A 1.5 m block is climbed; the 2.5 m pillar top is out of reach.
        let start = cell(6.0, 0.0, 5.0);
        let block = cell(9.5, 1.5, 3.0);
        assert!((nav.position(block).y - 1.5).abs() < 0.01);
        assert_ne!(cost(start, block), UNREACHED);
        assert_eq!(cost(start, cell(7.0, 2.5, 0.0)), UNREACHED);
        // Nobody stands under the low bar.
        assert!(nav.height(17, 41).is_none() && nav.height(17, 42).is_none());

        // Every place a runner can get to, it can leave again.
        let there = nav.routes(start, |_, _| true);
        for i in (0..nav.len()).filter(|&i| there.cost[i] != UNREACHED) {
            assert_ne!(cost(i, start), UNREACHED, "{}", nav.position(i));
        }
    }
}
