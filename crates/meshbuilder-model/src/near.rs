//! Search structures over the components of a mesh: which lie near a point or on a ray, and which
//! hang together.

use arc_base::math::{Point3, Vector3};

/// The items of a block. Fewer items mean more boxes to test, more items longer blocks to walk.
const BLOCK: usize = 64;

/// A box around points: its lowest and its highest corner.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bounds(Vector3, Vector3);

impl Bounds {
    /// The box around `points`; one that nothing meets without any.
    pub(crate) fn of(points: impl IntoIterator<Item = Point3>) -> Self {
        let start = Vector3::repeat(f64::INFINITY);
        let (low, high) = points.into_iter().fold((start, -start), |(low, high), p| {
            (low.inf(&p.coords), high.sup(&p.coords))
        });
        Self(low, high)
    }

    fn distance_squared(&self, p: &Point3) -> f64 {
        let gap = (self.0 - p.coords).sup(&(p.coords - self.1));
        gap.sup(&Vector3::zeros()).norm_squared()
    }

    /// Whether the ray from `start` along `way` comes near the box: within a ball around it that
    /// is a little larger than it.
    pub(crate) fn on_ray(&self, start: &Point3, way: &Vector3) -> bool {
        let middle = (self.0 + self.1) / 2.0 - start.coords;
        let radius = (self.1 - self.0).norm() * 0.500_001;
        let along = middle.dot(way);
        along >= -radius && middle.norm_squared() - along * along <= radius * radius * 1.000_001
    }
}

/// Items in blocks of neighbors, each block with a box around it. An item that moves only makes
/// the box of its block wrong, so following a changing mesh is cheap.
#[derive(Debug, Clone)]
pub(crate) struct Blocks {
    /// The items; each run of [`BLOCK`] of them is a block.
    order: Vec<u32>,
    boxes: Vec<Bounds>,
    /// The block of each item.
    place: Vec<u32>,
}

impl Blocks {
    /// The blocks of the items with these middles; `bounds` gives the box of one.
    pub(crate) fn new(middles: &[Point3], bounds: impl Fn(u32) -> Bounds) -> Self {
        let mut order: Vec<u32> = (0..).zip(middles).map(|(item, _)| item).collect();
        let middle = |item: u32| middles.get(item as usize).copied().unwrap_or_default();
        let mut parts = vec![order.as_mut_slice()];
        while let Some(part) = parts.pop() {
            if part.len() <= BLOCK {
                continue;
            }
            let around = Bounds::of(part.iter().map(|item| middle(*item)));
            let axis = (around.1 - around.0).imax();
            // Whole blocks on the left, so that every run of BLOCK items is a leaf.
            let half = (part.len() / 2).div_ceil(BLOCK) * BLOCK;
            let at = |item: &u32| middle(*item).coords.get(axis).copied().unwrap_or(0.0);
            part.select_nth_unstable_by(half, |a, b| at(a).total_cmp(&at(b)).then(a.cmp(b)));
            let (left, right) = part.split_at_mut(half);
            parts.extend([left, right]);
        }
        let mut place = vec![0; order.len()];
        for (block, items) in (0..).zip(order.chunks(BLOCK)) {
            for item in items {
                if let Some(slot) = place.get_mut(*item as usize) {
                    *slot = block;
                }
            }
        }
        let empty = vec![Bounds::of([]); order.len().div_ceil(BLOCK)];
        let mut out = Self {
            order,
            boxes: empty,
            place,
        };
        for block in 0..out.boxes.len() {
            out.refit_block(block, &bounds);
        }
        out
    }

    fn items(&self, block: usize) -> &[u32] {
        self.order.chunks(BLOCK).nth(block).unwrap_or(&[])
    }

    fn refit_block(&mut self, block: usize, bounds: &impl Fn(u32) -> Bounds) {
        let start = Bounds::of([]);
        let around = self.items(block).iter().map(|item| bounds(*item));
        let around = around.fold(start, |a, b| Bounds(a.0.inf(&b.0), a.1.sup(&b.1)));
        if let Some(slot) = self.boxes.get_mut(block) {
            *slot = around;
        }
    }

    /// Follows the move of `items`.
    pub(crate) fn refit(
        &mut self,
        items: impl Iterator<Item = u32>,
        bounds: impl Fn(u32) -> Bounds,
    ) {
        let mut blocks: Vec<u32> = items
            .filter_map(|item| self.place.get(item as usize).copied())
            .collect();
        blocks.sort_unstable();
        blocks.dedup();
        for block in blocks {
            self.refit_block(block as usize, &bounds);
        }
    }

    fn blocks(&self) -> impl Iterator<Item = (&Bounds, &[u32])> {
        self.boxes.iter().zip(self.order.chunks(BLOCK))
    }

    /// The items whose block is within `radius` of `p`.
    pub(crate) fn around(&self, p: Point3, radius: f64) -> impl Iterator<Item = u32> + '_ {
        self.blocks()
            .filter(move |(b, _)| b.distance_squared(&p) <= radius * radius)
            .flat_map(|(_, items)| items.iter().copied())
    }

    /// The items whose block the ray from `start` along the unit vector `way` may meet.
    pub(crate) fn along(&self, start: Point3, way: Vector3) -> impl Iterator<Item = u32> + '_ {
        self.blocks()
            .filter(move |(b, _)| b.on_ray(&start, &way))
            .flat_map(|(_, items)| items.iter().copied())
    }

    /// The distance from `p` to the nearest item, each a point that `at` gives; `limit` when none
    /// is nearer than that.
    pub(crate) fn nearest(&self, p: &Point3, limit: f64, at: impl Fn(u32) -> Point3) -> f64 {
        let mut best = limit * limit;
        for (around, items) in self.blocks() {
            if around.distance_squared(p) < best {
                let distances = items.iter().map(|item| (at(*item) - p).norm_squared());
                best = distances.fold(best, f64::min);
            }
        }
        best.sqrt()
    }
}

/// A list of items for each vertex, in one piece of memory.
#[derive(Debug, Clone, Default)]
pub(crate) struct Lists {
    ends: Vec<usize>,
    items: Vec<u32>,
}

impl Lists {
    /// The lists of `count` vertices from pairs of a vertex and an item, in the order of the
    /// pairs.
    pub(crate) fn new(count: usize, pairs: impl Iterator<Item = [u32; 2]> + Clone) -> Self {
        // The slot of a vertex holds the start of its list first and moves to the end of it.
        let mut ends = vec![0_usize; count + 1];
        for [vertex, _] in pairs.clone() {
            if let Some(slot) = ends.get_mut(vertex as usize + 1) {
                *slot += 1;
            }
        }
        let mut sum = 0;
        for slot in &mut ends {
            sum += *slot;
            *slot = sum;
        }
        let mut items = vec![0; sum];
        for [vertex, item] in pairs {
            if let Some(slot) = ends.get_mut(vertex as usize)
                && let Some(place) = items.get_mut(*slot)
            {
                *place = item;
                *slot += 1;
            }
        }
        ends.pop();
        Self { ends, items }
    }

    /// The list of `vertex`.
    pub(crate) fn of(&self, vertex: u32) -> &[u32] {
        let vertex = vertex as usize;
        let before = vertex.checked_sub(1).and_then(|v| self.ends.get(v));
        let start = before.copied().unwrap_or(0);
        let end = self.ends.get(vertex).copied().unwrap_or(start);
        self.items.get(start..end).unwrap_or(&[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_find_what_a_plain_search_finds_also_after_a_move() {
        let mut points: Vec<Point3> = (0..1000_u32)
            .map(|i| {
                let i = f64::from(i);
                Point3::new((i * 0.37).sin(), (i * 0.71).cos(), (i * 1.3).sin())
            })
            .collect();
        let mut blocks = Blocks::new(&points, |i| Bounds::of([points[i as usize]]));
        for moved in [false, true] {
            if moved {
                for p in &mut points[100..200] {
                    p.x += 3.0;
                }
                blocks.refit(100..200, |i| Bounds::of([points[i as usize]]));
            }
            let at = |i: u32| points[i as usize];
            for center in [Point3::new(0.1, 0.2, 0.3), Point3::new(3.0, 0.0, 0.0)] {
                let near = |i: &u32| (at(*i) - center).norm() <= 0.4;
                let mut found: Vec<u32> = blocks.around(center, 0.4).filter(near).collect();
                found.sort_unstable();
                let plain: Vec<u32> = (0..1000).filter(near).collect();
                assert_eq!(found, plain);
                let distances = points.iter().map(|p| (p - center).norm());
                let least = distances.fold(9.0, f64::min);
                assert!((blocks.nearest(&center, 9.0, at) - least).abs() < 1e-12);
                assert!((blocks.nearest(&center, 1e-3, at) - 1e-3).abs() < 1e-12);
            }
        }
    }
}
