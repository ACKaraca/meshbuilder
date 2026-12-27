//! What the cutting and joining operations share: the faces around a vertex in order, parts of
//! faces that meet at a vertex, loops of sides, and faces split along edges.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use arc_base::math::{Matrix3, Point2, Point3, Vector3};
use arc_base::{Error, Limits, Result, Tolerance};

use crate::edit::{Links, key};
use crate::error::codes;
use crate::mesh::{PolyMesh, plane_axes, sides};

/// Refuses to make `count` components beyond `limits`, before anything is allocated.
pub(crate) fn check_room(count: u64, limits: &Limits) -> Result<()> {
    if count > limits.array_length.min(u64::from(u32::MAX)) {
        return Err(Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "vertices"));
    }
    Ok(())
}

/// Refuses a result with edges of more than two faces that `before` did not have.
pub(crate) fn check_shared(before: &PolyMesh, after: &PolyMesh) -> Result<()> {
    if after.edges().non_manifold > before.edges().non_manifold {
        return Err(Error::new(codes::EDGE_SHARED));
    }
    Ok(())
}

/// The faces around a vertex that hang together over edges, counterclockwise seen from outside.
#[derive(Debug, Clone, Default)]
pub(crate) struct Fan {
    /// The other ends of the edges at the vertex. The face `i` lies between the edges `i` and
    /// `i + 1`; in a closed fan the last one lies between the last edge and the first.
    pub ends: Vec<u32>,
    /// The faces.
    pub faces: Vec<usize>,
    /// Whether the faces run all the way around.
    pub closed: bool,
}

/// The fans at the vertex `v`; one at an ordinary vertex.
///
/// # Errors
/// `mb.model.edge_shared` when an edge at `v` has more than two faces, or two that look in
/// opposite directions.
pub(crate) fn fans(mesh: &PolyMesh, links: &Links, v: u32) -> Result<Vec<Fan>> {
    // By the end of the edge a face leaves `v` over: the face and the edge it comes back over.
    let mut leaving: BTreeMap<u32, (usize, u32)> = BTreeMap::new();
    let mut coming: HashSet<u32> = HashSet::new();
    for face in links.at_vertex(v) {
        let Some((_, corners)) = mesh.faces().get(*face) else {
            continue;
        };
        let at = |[a, b]: [u32; 2], which: u32| if a == which { Some(b) } else { None };
        let next = sides(corners).find_map(|side| at(side, v));
        let before = sides(corners).find_map(|[a, b]| at([b, a], v));
        if let (Some(next), Some(before)) = (next, before)
            && (leaving.insert(next, (*face, before)).is_some() || !coming.insert(before))
        {
            return Err(Error::new(codes::EDGE_SHARED));
        }
    }
    let mut out = Vec::new();
    while let Some(start) = leaving
        .keys()
        .find(|end| !coming.contains(end))
        .or_else(|| leaving.keys().next())
        .copied()
    {
        let mut fan = Fan {
            ends: vec![start],
            ..Fan::default()
        };
        let mut end = start;
        while let Some((face, before)) = leaving.remove(&end) {
            coming.remove(&before);
            fan.faces.push(face);
            if before == start {
                fan.closed = true;
                break;
            }
            fan.ends.push(before);
            end = before;
        }
        out.push(fan);
    }
    Ok(out)
}

/// The vector `o` with `o · n = 1` for every one of `normals`, as well as one vector can, and
/// the shortest of them: a vertex moved by it stays on all planes moved by 1.
pub(crate) fn offset(normals: &[Vector3]) -> Vector3 {
    let mut squares = Matrix3::zeros();
    let mut sum = Vector3::zeros();
    for n in normals {
        squares += n * n.transpose();
        sum += n;
    }
    let parts = squares.symmetric_eigen();
    // Directions in which the planes hardly differ would send the vertex far away.
    let least = squares.trace() * 1.0e-3;
    let axes = parts
        .eigenvalues
        .iter()
        .zip(parts.eigenvectors.column_iter());
    axes.filter(|(value, _)| **value > least)
        .map(|(value, axis)| axis * (axis.dot(&sum) / value))
        .sum()
}

/// The parts into which picked faces fall at their vertices and over their edges.
#[derive(Debug)]
pub(crate) struct Parts {
    /// Per face and corner vertex the part of the faces around that vertex the face belongs to:
    /// two picked faces that only touch at a vertex are two parts there.
    pub corner: HashMap<(usize, u32), usize>,
    /// Per face the first face of those it hangs together with over edges.
    pub region: BTreeMap<usize, usize>,
    /// The sides with the picked face beside them in the same region.
    pub inner: HashSet<[u32; 2]>,
}

impl Parts {
    /// The parts of `faces`; a face for which `alone` is true hangs together with no other.
    pub(crate) fn of(
        mesh: &PolyMesh,
        faces: &BTreeSet<usize>,
        alone: impl Fn(usize) -> bool,
    ) -> Self {
        fn root<K: Copy + Eq + std::hash::Hash>(parent: &HashMap<K, K>, mut at: K) -> K {
            while let Some(up) = parent.get(&at).filter(|up| **up != at) {
                at = *up;
            }
            at
        }
        /// Joins two sets; the smaller root stays, so a set is named by its first member.
        fn join<K: Copy + Ord + std::hash::Hash>(parent: &mut HashMap<K, K>, a: K, b: K) {
            let (a, b) = (root(parent, a), root(parent, b));
            parent.insert(a.max(b), a.min(b));
        }
        let rings = || {
            let faces = faces.iter();
            faces.filter_map(|f| Some((*f, &mesh.faces().get(*f)?.1)))
        };
        let mut on: HashMap<[u32; 2], usize> = HashMap::new();
        for (face, corners) in rings().filter(|(f, _)| !alone(*f)) {
            on.extend(sides(corners).map(|side| (side, face)));
        }
        let mut corner: HashMap<(usize, u32), (usize, u32)> = HashMap::new();
        let mut region: HashMap<usize, usize> = HashMap::new();
        let mut inner = HashSet::new();
        for (face, corners) in rings().filter(|(f, _)| !alone(*f)) {
            for [a, b] in sides(corners) {
                if let Some(other) = on.get(&[b, a]) {
                    inner.insert([a, b]);
                    join(&mut region, face, *other);
                    join(&mut corner, (face, a), (*other, a));
                    join(&mut corner, (face, b), (*other, b));
                }
            }
        }
        let corners = rings().flat_map(|(f, corners)| corners.iter().map(move |v| (f, *v)));
        Self {
            corner: corners.map(|at| (at, root(&corner, at).0)).collect(),
            region: faces.iter().map(|f| (*f, root(&region, *f))).collect(),
            inner,
        }
    }
}

/// The simple loops that directed `steps` close to; chains that stay open are left out.
pub(crate) fn loops(steps: impl IntoIterator<Item = [u32; 2]>) -> Vec<Vec<u32>> {
    let mut next: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for [a, b] in steps {
        next.entry(a).or_default().push(b);
    }
    for ends in next.values_mut() {
        // Taken from the back, so in increasing order.
        ends.sort_unstable_by(|a, b| b.cmp(a));
    }
    let mut out = Vec::new();
    while let Some((start, _)) = next.first_key_value() {
        let mut path = vec![*start];
        while let Some(at) = path.last().copied() {
            let Some(end) = next.get_mut(&at).and_then(Vec::pop) else {
                // A dead end: the step here belongs to no loop.
                next.remove(&at);
                path.pop();
                continue;
            };
            // A vertex met again closes a loop, which leaves the path.
            if let Some(first) = path.iter().position(|v| *v == end) {
                out.push(path.split_off(first));
            }
            path.push(end);
        }
    }
    out
}

/// `points` in the plane across `normal`, seen from its tip.
pub(crate) fn flat(points: &[Point3], normal: &Vector3) -> Vec<Point2> {
    let origin = points.first().copied().unwrap_or_else(Point3::origin);
    let (u, v) = plane_axes(normal);
    let place = |p: &Point3| Point2::new((p - origin).dot(&u), (p - origin).dot(&v));
    points.iter().map(place).collect()
}

/// Twice the area of the triangle `a`, `b`, `c`; negative when it runs clockwise.
pub(crate) fn turn(a: Point2, b: Point2, c: Point2) -> f64 {
    (b - a).perp(&(c - a))
}

/// Whether `p` lies inside the outline `ring`.
pub(crate) fn inside(ring: &[Point2], p: Point2) -> bool {
    let mut inside = false;
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y) {
            inside = !inside;
        }
    }
    inside
}

/// Whether two sides of the outline `ring` that are not neighbors cross or touch.
pub(crate) fn crosses(ring: &[Point2]) -> bool {
    let next = ring.iter().copied().cycle().skip(1);
    let sides: Vec<_> = ring.iter().copied().zip(next).collect();
    let last = sides.len().saturating_sub(1);
    let near = |a: f64, b: f64, c: f64, d: f64| a.min(b) <= c.max(d) && c.min(d) <= a.max(b);
    sides.iter().enumerate().any(|(n, (a, b))| {
        // The first and the last side are neighbors.
        let others = if n == 0 { last } else { sides.len() };
        sides.iter().take(others).skip(n + 2).any(|(c, d)| {
            near(a.x, b.x, c.x, d.x)
                && near(a.y, b.y, c.y, d.y)
                && turn(*a, *b, *c) * turn(*a, *b, *d) <= 0.0
                && turn(*c, *d, *a) * turn(*c, *d, *b) <= 0.0
        })
    })
}

/// Whether the straight way between the corners `i` and `j` of the outline `ring` runs inside it
/// and touches no other corner.
pub(crate) fn sees(ring: &[Point2], i: usize, j: usize) -> bool {
    let (Some(&a), Some(&b)) = (ring.get(i), ring.get(j)) else {
        return false;
    };
    let way = b - a;
    let corners = ring.iter().enumerate();
    let touched = corners.filter(|(k, _)| ![i, j].contains(k)).any(|(_, p)| {
        let part = ((p - a).dot(&way) / way.norm_squared()).clamp(0.0, 1.0);
        (p - (a + way * part)).norm() <= Tolerance::DEFAULT.linear
    });
    let mut others = ring.iter().zip(ring.iter().cycle().skip(1));
    !touched
        && inside(ring, a + way / 2.0)
        && !others.any(|(c, d)| {
            turn(a, b, *c) * turn(a, b, *d) < 0.0 && turn(*c, *d, a) * turn(*c, *d, b) < 0.0
        })
}

/// Splits `rings` along the way from the vertex `a` to the vertex `b`, when one of them has
/// both and they are no neighbors in it.
pub(crate) fn split_ring(rings: &mut Vec<Vec<u32>>, a: u32, b: u32) {
    for at in 0..rings.len() {
        let Some(ring) = rings.get_mut(at) else {
            continue;
        };
        let place = |v: u32| ring.iter().position(|x| *x == v);
        let (Some(i), Some(j)) = (place(a), place(b)) else {
            continue;
        };
        let (i, j) = (i.min(j), i.max(j));
        if j - i < 2 || i + ring.len() - j < 2 {
            continue;
        }
        let mut other = ring.split_off(j);
        let part = ring.get(i..).unwrap_or_default().to_vec();
        let end = other.first().copied();
        ring.truncate(i + 1);
        ring.append(&mut other);
        // `ring` now runs over `a`-`b`; the other part runs back over it.
        rings.push(part.into_iter().chain(end).collect());
        return;
    }
}

/// Splits the area inside `rings` into faces without holes, so that each of `edges` lies
/// between two of them. The rings and edges are indices into `points`; outlines run
/// counterclockwise and holes clockwise. Where the edges alone do not cut the area into such
/// faces, as with a hole or an edge that ends inside, the shortest links are added.
///
/// `None` when an edge leaves the area or crosses another one.
pub(crate) fn partition(
    points: &[Point2],
    rings: &[Vec<u32>],
    edges: &[[u32; 2]],
) -> Option<Vec<Vec<u32>>> {
    let triangles = arc_geom::triangulate_graph(points, rings, edges).ok()?;
    // The faces so far by the directed sides of the triangles.
    let mut beside: BTreeMap<[u32; 2], usize> = BTreeMap::new();
    let mut parts: Vec<Vec<u32>> = Vec::with_capacity(triangles.len());
    for triangle in &triangles {
        beside.extend(sides(triangle).map(|side| (side, parts.len())));
        parts.push(triangle.to_vec());
    }
    let fixed: HashSet<[u32; 2]> = edges.iter().map(|e| key(*e)).collect();
    let whole = rings
        .iter()
        .flat_map(|ring| sides(ring))
        .all(|side| beside.contains_key(&side) && !beside.contains_key(&[side[1], side[0]]))
        && fixed
            .iter()
            .all(|[a, b]| beside.contains_key(&[*a, *b]) && beside.contains_key(&[*b, *a]));
    if !whole {
        return None;
    }
    let length = |[a, b]: [u32; 2]| match (points.get(a as usize), points.get(b as usize)) {
        (Some(a), Some(b)) => (b - a).norm_squared(),
        _ => 0.0,
    };
    let mut links: Vec<[u32; 2]> = beside
        .keys()
        .copied()
        .filter(|[a, b]| a < b && beside.contains_key(&[*b, *a]) && !fixed.contains(&[*a, *b]))
        .collect();
    // The longest first, so that the links that have to stay are short.
    links.sort_by(|a, b| length(*b).total_cmp(&length(*a)));
    let mut into: Vec<usize> = (0..parts.len()).collect();
    for [a, b] in links {
        let part = |side: [u32; 2]| {
            let mut at = *beside.get(&side)?;
            while let Some(up) = into.get(at).filter(|up| **up != at) {
                at = *up;
            }
            Some(at)
        };
        let (left, right) = (part([a, b])?, part([b, a])?);
        let (one, two) = (parts.get(left)?, parts.get(right)?);
        let known: HashSet<u32> = one.iter().copied().collect();
        // Faces that meet anywhere else would enclose a hole or touch themselves.
        if left == right || two.iter().filter(|v| known.contains(v)).count() != 2 {
            continue;
        }
        // `one` runs from `a` to `b`: the rest of `two`, from `a` around to `b`, goes between.
        let from = two.iter().position(|v| *v == a)?;
        let between = two.iter().cycle().skip(from + 1).take(two.len() - 2);
        let at = one.iter().position(|v| *v == a)?;
        let (head, tail) = one.split_at(at + 1);
        let merged = head.iter().chain(between).chain(tail).copied().collect();
        *parts.get_mut(left)? = merged;
        parts.get_mut(right)?.clear();
        *into.get_mut(right)? = left;
    }
    parts.retain(|part| !part.is_empty());
    Some(parts)
}

/// The unit vector from `a` to `b`; `None` when they are closer than the linear tolerance.
pub(crate) fn direction(a: Point3, b: Point3) -> Option<Vector3> {
    (b - a).try_normalize(Tolerance::DEFAULT.linear)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;

    #[test]
    fn a_ring_with_a_hole_becomes_two_faces_and_a_dangling_edge_is_linked() {
        let square = |r: f64| [[-r, -r], [r, -r], [r, r], [-r, r]];
        let points: Vec<Point2> = square(2.0)
            .into_iter()
            .chain(square(1.0))
            .map(Point2::from)
            .collect();
        let rings = [vec![0, 1, 2, 3], vec![7, 6, 5, 4]];
        let parts = partition(&points, &rings, &[]).unwrap();
        let area = |ring: &Vec<u32>| -> f64 {
            let p: Vec<Point2> = ring.iter().map(|i| points[*i as usize]).collect();
            p.windows(2).map(|w| turn(p[0], w[0], w[1]) / 2.0).sum()
        };
        assert_eq!(parts.len(), 2);
        assert!((parts.iter().map(area).sum::<f64>() - 12.0).abs() < 1e-12);
        // An edge that ends inside the outline.
        let parts = partition(&points[..5], &rings[..1], &[[0, 4]]).unwrap();
        assert_eq!(parts.len(), 2);
        assert!((parts.iter().map(area).sum::<f64>() - 16.0).abs() < 1e-12);
        // An edge that leaves the area.
        assert!(partition(&points, &rings, &[[4, 6]]).is_none());
    }

    #[test]
    fn loops_that_touch_come_apart_and_open_chains_are_left_out() {
        let steps = [[0, 1], [1, 2], [2, 0], [2, 3], [3, 4], [4, 2], [4, 5]];
        let mut found = loops(steps);
        found.iter_mut().for_each(|l| l.sort_unstable());
        found.sort();
        assert_eq!(found, [vec![0, 1, 2], vec![2, 3, 4]]);
    }

    #[test]
    fn an_offset_vertex_stays_on_every_plane() {
        let normals = [Vector3::x(), Vector3::x(), Vector3::y(), Vector3::z()];
        let o = offset(&normals);
        assert!((o - Vector3::new(1.0, 1.0, 1.0)).norm() < 1e-12);
        assert!((offset(&normals[..1]) - Vector3::x()).norm() < 1e-12);
    }
}
