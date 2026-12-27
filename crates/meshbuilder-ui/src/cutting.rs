//! Drawing the line of a cut in the viewport: the path of the knife and the plane of the slice.
//!
//! The points and the plane are kept in the coordinates of the edited object, as the commands
//! take them. Affine maps keep planes, sides and the order along a line, so the way over the
//! faces is also found there, whatever the placement of the object is.

use std::sync::{Arc, OnceLock};

use arc_base::math::{Point3, Vector3};
use arc_base::{Error, ErrorCode, ObjectId, Result};
use arc_geom::view::Projection;
use arc_ui::egui::PointerButton;
use arc_ui::hooks::OverlayColor;
use arc_ui::{OptionControl, PointerEvent, PointerKind, ProductOverlay};
use meshbuilder_model::PolyMesh;
use meshbuilder_model::edit::{Links, key};
use meshbuilder_model::mesh::{newell, sides};
use meshbuilder_model::operation::Selection;
use meshbuilder_model::transform::Matrix;
use serde_json::{Map, Value, json};

use crate::error::codes;
use crate::focus::converted;
use crate::gizmo::mark;
use crate::live::{Edited, Live};
use crate::pick::{Component, Mode, Placed, Pointer, TOUCH, near};
use crate::session::{Session, Subject};

const KNIFE: &str = "meshbuilder.mesh.knife";
const SLICE: &str = "meshbuilder.mesh.slice";

/// The option that takes back the last click.
pub(crate) const BACK: &str = "cut.back";

/// The color of the line, that of picked parts: the selected object under it has the other colors.
const LINE: OverlayColor = OverlayColor::Rgba([255, 145, 30, 255]);
/// The clicks on the screen are nearer than this many pixels: they are one place.
const LEAST_LINE: f64 = 4.0;
/// The most faces a line between two clicks passes; the command takes no more points either.
const MAX_WAY: usize = 1024;
/// A corner nearer to the line than this part of the size of the mesh lies on it.
const ON_LINE: f64 = 1.0e-7;
/// Differences below this part of the size of the mesh, or of the way between two clicks, are
/// rounding.
const ROUNDING: f64 = 1.0e-9;

struct Message {
    message_id: &'static str,
}

const BACK_LABEL: Message = Message {
    message_id: "mb-ui-cut-back",
};
const KNIFE_FIRST: Message = Message {
    message_id: "mb-ui-knife-first",
};
const KNIFE_NEXT: Message = Message {
    message_id: "mb-ui-knife-next",
};
const SLICE_FIRST: Message = Message {
    message_id: "mb-ui-slice-first",
};
const SLICE_NEXT: Message = Message {
    message_id: "mb-ui-slice-next",
};

/// Whether the line of `command` is drawn in the view.
pub(crate) fn draws(command: &str) -> bool {
    [KNIFE, SLICE].contains(&command)
}

/// What a drawn cut works on: the picked faces for the slice, else the whole mesh.
pub(crate) fn scope(command: &str, mesh: &PolyMesh, picked: &Selection) -> Selection {
    if command == KNIFE {
        Selection::default()
    } else {
        converted(mesh, picked, Mode::Face)
    }
}

/// Takes the points of the knife out of the settings a panel shows: they are drawn, and a long
/// path would fill the panel with numbers.
pub(crate) fn hide_points(command: &str, schema: &mut Value) {
    let properties = schema.get_mut("properties").and_then(Value::as_object_mut);
    if let Some(properties) = properties.filter(|_| command == KNIFE) {
        properties.remove("points");
    }
}

/// The line that a running tool draws.
#[derive(Debug)]
pub(crate) struct Cut {
    line: Line,
    /// The button is down on a point of the knife.
    pressed: bool,
}

#[derive(Debug)]
enum Line {
    Knife(Box<Knife>),
    Slice(Slice),
}

/// What a place on the surface lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Vertex(u32),
    /// The smaller index first.
    Edge([u32; 2]),
    Face(usize),
}

/// A place on the surface in the coordinates of the object.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    at: Point3,
    spot: Spot,
}

/// The part of the path that one click added: the places where it passes edges, then the click.
type Leg = Vec<Place>;

/// The path of the knife.
#[derive(Debug)]
struct Knife {
    placed: Placed,
    links: Links,
    world: Matrix,
    inverse: Matrix,
    /// The triangles of each face.
    triangles: Vec<Vec<[Point3; 3]>>,
    /// The normal of each face.
    normals: Vec<Vector3>,
    size: f64,
    legs: Vec<Leg>,
    /// The path to the pointer, or why there is none.
    next: Option<std::result::Result<Leg, ErrorCode>>,
    /// Where the pointer is, in the coordinates of the scene.
    pointer: Option<Point3>,
    /// Why the last click added nothing.
    problem: Option<ErrorCode>,
}

/// The line across the view that the slice follows.
#[derive(Debug, Default)]
struct Slice {
    first: Option<Point3>,
    second: Option<Point3>,
    /// The line is long enough to give a plane.
    drawn: bool,
}

/// The plane through the line of sight and two places, with the way along it.
struct Way {
    normal: Vector3,
    origin: Point3,
    /// The eye of a perspective view with the direction to the first place.
    eye: Option<(Point3, Vector3)>,
    /// The direction in the plane across the line of sight.
    across: Vector3,
    /// The distance of the second place along the way.
    end: f64,
}

impl Way {
    fn new(from: Point3, to: Point3, eye: Option<Point3>, sight: Vector3) -> Option<Self> {
        let first = eye.map_or(sight, |eye| from - eye).try_normalize(0.0)?;
        let normal = first.cross(&(to - from)).try_normalize(0.0)?;
        let mut out = Self {
            normal,
            origin: from,
            eye: eye.map(|eye| (eye, first)),
            across: normal.cross(&first),
            end: 1.0,
        };
        out.end = out.part(&to);
        (out.end.is_finite() && out.end != 0.0).then_some(out)
    }

    /// How far `p` is on the way as the viewer sees it: 0 at the first place, 1 at the second.
    fn part(&self, p: &Point3) -> f64 {
        let far = match self.eye {
            Some((eye, first)) => {
                let way = p - eye;
                way.dot(&self.across).atan2(way.dot(&first))
            }
            None => (p - self.origin).dot(&self.across),
        };
        far / self.end
    }
}

/// Where the ray from `start` along `direction` meets a triangle, as a multiple of `direction`.
fn meet(start: &Point3, direction: &Vector3, [a, b, c]: &[Point3; 3]) -> Option<f64> {
    let (u, v) = (b - a, c - a);
    let across = direction.cross(&v);
    let volume = u.dot(&across);
    let to_start = start - a;
    let first = to_start.dot(&across) / volume;
    let turned = to_start.cross(&u);
    let second = direction.dot(&turned) / volume;
    let far = v.dot(&turned) / volume;
    // A ray along the triangle divides by zero, and no comparison holds for the result.
    let inside = first >= -ROUNDING && second >= -ROUNDING && first + second <= 1.0 + ROUNDING;
    (inside && far > 0.0 && far.is_finite()).then_some(far)
}

impl Knife {
    fn new(object: ObjectId, mesh: &Arc<PolyMesh>, world: Matrix, inverse: Matrix) -> Self {
        let of_face = |corners: &Vec<u32>| {
            let triangles = mesh.triangulate_face(corners).into_iter();
            let points = triangles.filter_map(|t| mesh.corner_positions(&t).try_into().ok());
            points.collect()
        };
        let faces = mesh.faces().iter();
        let points: Vec<Point3> = mesh.vertices().iter().map(|(_, p)| *p).collect();
        let first = points.first().copied().unwrap_or_else(Point3::origin);
        Self {
            links: Links::of(mesh),
            world,
            inverse,
            triangles: faces.clone().map(|(_, corners)| of_face(corners)).collect(),
            normals: faces
                .map(|(_, c)| newell(&mesh.corner_positions(c)).unwrap_or_default())
                .collect(),
            size: points
                .iter()
                .map(|p| (p - first).norm())
                .fold(0.0, f64::max),
            placed: Placed {
                object,
                mesh: Arc::clone(mesh),
                points: points.iter().map(|p| world.point(p)).collect(),
                mirrored: world.is_mirrored(),
                edges: OnceLock::new(),
            },
            legs: Vec::new(),
            next: None,
            pointer: None,
            problem: None,
        }
    }

    /// The first face the ray meets, with the distance along `direction`.
    // shortcut: every triangle is looked at, which takes milliseconds on a mesh of a million; use
    // a tree of `arc-mesh` when one can own its mesh.
    fn hit(&self, start: &Point3, direction: &Vector3) -> Option<(f64, usize)> {
        let faces = self.triangles.iter().enumerate();
        let hits = faces.flat_map(|(face, triangles)| {
            let hits = triangles.iter();
            hits.filter_map(move |t| Some((meet(start, direction, t)?, face)))
        });
        hits.min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Whether no face lies between the viewer and `p`, a point of the scene.
    fn is_visible(&self, pointer: &Pointer, p: &Point3) -> bool {
        let Some((start, direction, distance)) = pointer.sight(p) else {
            return false;
        };
        let (start, direction) = (self.inverse.point(&start), self.inverse.vector(&direction));
        self.hit(&start, &direction)
            .is_none_or(|(far, _)| far >= distance * (1.0 - TOUCH))
    }

    fn component(&self, component: Component) -> Option<Spot> {
        let vertices = self.placed.mesh.vertices();
        let index = |id| {
            let index = vertices.iter().position(|(other, _)| *other == id)?;
            u32::try_from(index).ok()
        };
        Some(match component {
            Component::Vertex(id) => Spot::Vertex(index(id)?),
            Component::Edge([a, b]) => Spot::Edge(key([index(a)?, index(b)?])),
            Component::Face(_) => return None,
        })
    }

    /// The place under the pointer: the first click, else a vertex, an edge or a face.
    fn place(&self, pointer: &Pointer) -> Option<Place> {
        if self.legs.len() > 2
            && let Some(first) = self.legs.first().and_then(|leg| leg.last())
            && apart(pointer, &self.world.point(&first.at)) <= crate::pick::APERTURE
        {
            return Some(*first);
        }
        for mode in [Mode::Vertex, Mode::Edge] {
            let mut found = near(pointer, &self.placed, mode);
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            let seen = found.iter().find(|(_, p, _)| self.is_visible(pointer, p));
            if let Some((_, p, component)) = seen {
                return Some(Place {
                    at: self.inverse.point(p),
                    spot: self.component(*component)?,
                });
            }
        }
        let (start, direction, _) = pointer.sight(&pointer.at)?;
        let (start, direction) = (self.inverse.point(&start), self.inverse.vector(&direction));
        let (far, face) = self.hit(&start, &direction)?;
        Some(Place {
            at: start + direction * far,
            spot: Spot::Face(face),
        })
    }

    fn faces_at(&self, spot: Spot) -> Vec<usize> {
        match spot {
            Spot::Vertex(v) => self.links.at_vertex(v).to_vec(),
            Spot::Edge(edge) => self.links.at_edge(edge).to_vec(),
            Spot::Face(face) => vec![face],
        }
    }

    /// Whether `p`, a point of the plane of `face`, lies in it or on its border.
    fn is_within(&self, face: usize, p: &Point3) -> bool {
        let up = self.normals.get(face).copied().unwrap_or_default();
        let mut triangles = self.triangles.get(face).into_iter().flatten();
        triangles.any(|[a, b, c]| {
            [(a, b), (b, c), (c, a)].into_iter().all(|(a, b)| {
                let side = b - a;
                side.cross(&(p - a)).dot(&up) >= -ROUNDING * self.size * side.norm()
            })
        })
    }

    /// Whether a line over `face` through `p` can be seen: the face looks at the viewer, or the
    /// mesh is open and shows its inside there.
    fn can_be_drawn(&self, face: usize, p: &Point3, pointer: &Pointer) -> bool {
        let Some((_, sight, _)) = pointer.sight(&self.world.point(p)) else {
            return false;
        };
        let up = self.normals.get(face).copied().unwrap_or_default();
        self.inverse.vector(&sight).dot(&up) <= 0.0
            || self.is_visible(pointer, &self.world.point(p))
    }

    /// Where the way leaves `face` after `here`, or `to` when it lies on the face before that.
    fn exit(&self, face: usize, here: &Place, to: &Place, way: &Way) -> Option<(f64, Place)> {
        let done = way.part(&here.at) + ROUNDING;
        let corner = |v: u32| {
            let (_, p) = self.placed.mesh.vertices().get(v as usize)?;
            let off = (p - way.origin).dot(&way.normal);
            let on = off.abs() <= ON_LINE * self.size;
            Some((*p, if on { 0.0 } else { off }))
        };
        let (_, corners) = self.placed.mesh.faces().get(face)?;
        let crossing = |side: [u32; 2]| {
            let edge = key(side);
            let ((a, off_a), (b, off_b)) = (corner(edge[0])?, corner(edge[1])?);
            (off_a * off_b < 0.0).then(|| Place {
                at: a + (b - a) * (off_a / (off_a - off_b)),
                spot: Spot::Edge(edge),
            })
        };
        let vertex = |v: u32| {
            let (at, off) = corner(v)?;
            let spot = Spot::Vertex(v);
            (off == 0.0).then_some(Place { at, spot })
        };
        let places = sides(corners)
            .filter_map(crossing)
            .chain(corners.iter().filter_map(|v| vertex(*v)))
            .map(|place| (way.part(&place.at), place));
        let (last, target) = if self.faces_at(to.spot).contains(&face) {
            (1.0 - ROUNDING, Some((1.0, *to)))
        } else {
            (1.0 + ROUNDING, None)
        };
        places
            .filter(|(part, _)| *part > done && *part < last)
            .chain(target)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(_, place)| self.is_within(face, &here.at.lerp(&place.at, 0.5)))
    }

    /// The way over the faces from the last click to `to`: the places where it passes an edge or
    /// a vertex, then `to`. `None` when it leaves the surface.
    fn walk(&self, to: Place, pointer: &Pointer) -> Option<Leg> {
        let from = *self.legs.last()?.last()?;
        let camera = &pointer.camera;
        let eye = match camera.projection() {
            Projection::Perspective { .. } => Some(self.inverse.point(&camera.eye())),
            Projection::Orthographic { .. } => None,
        };
        let sight = self.inverse.vector(&camera.forward());
        let way = Way::new(from.at, to.at, eye, sight)?;
        // The places that can be reached, each with the index of the one before.
        let mut reached = vec![(from, 0)];
        let mut next = 0;
        while let Some((here, _)) = reached.get(next).copied()
            && reached.len() <= MAX_WAY
        {
            for face in self.faces_at(here.spot) {
                let Some((_, place)) = self.exit(face, &here, &to, &way) else {
                    continue;
                };
                if (place != to && reached.iter().any(|(other, _)| other.spot == place.spot))
                    || !self.can_be_drawn(face, &here.at.lerp(&place.at, 0.5), pointer)
                {
                    continue;
                }
                reached.push((place, next));
                if place == to {
                    let mut leg = vec![place];
                    let mut at = next;
                    while at > 0 {
                        let (place, before) = reached.get(at).copied()?;
                        leg.push(place);
                        at = before;
                    }
                    leg.reverse();
                    return Some(leg);
                }
            }
            next += 1;
        }
        None
    }

    fn follow(&mut self, pointer: &Pointer) {
        let place = self.place(pointer);
        self.pointer = Some(place.map_or(pointer.at, |p| self.world.point(&p.at)));
        self.next = Some(match place {
            None => Err(codes::CUT_OFF_SURFACE),
            Some(place) if self.legs.is_empty() => Ok(vec![place]),
            Some(place) => {
                let last = self.legs.last().and_then(|leg| leg.last());
                let far = last.map_or(0.0, |last| (last.at - place.at).norm());
                if far <= ROUNDING * self.size {
                    // The same place again adds nothing.
                    Ok(Vec::new())
                } else {
                    self.walk(place, pointer).ok_or(codes::CUT_LEAVES_SURFACE)
                }
            }
        });
    }

    /// Adds what [`Knife::follow`] found.
    fn click(&mut self) {
        self.problem = None;
        match self.next.take() {
            Some(Ok(leg)) if !leg.is_empty() => self.legs.push(leg),
            Some(Err(code)) => self.problem = Some(code),
            _ => {}
        }
    }

    fn write(&self, settings: &mut Map<String, Value>) {
        let places = self.legs.iter().flatten();
        let points: Vec<[f64; 3]> = places.map(|p| [p.at.x, p.at.y, p.at.z]).collect();
        settings.insert("points".into(), json!(points));
    }

    fn overlays(&self) -> Vec<ProductOverlay> {
        let at = |place: &Place| self.world.point(&place.at);
        let path = |points: Vec<Point3>, dashed| ProductOverlay::Path { points, dashed };
        let dot = |p: Point3, color| mark(p, "\u{25cf}", 10.0).colored(color);
        let mut out = Vec::new();
        let drawn: Vec<Point3> = self.legs.iter().flatten().map(at).collect();
        let last = drawn.last().copied();
        if drawn.len() > 1 {
            out.push(path(drawn, false).colored(LINE));
        }
        match (&self.next, last, self.pointer) {
            (Some(Ok(leg)), last, _) => {
                let points: Vec<Point3> = last.into_iter().chain(leg.iter().map(at)).collect();
                if let Some(end) = points.last() {
                    out.push(dot(*end, LINE));
                }
                if points.len() > 1 {
                    out.push(path(points, false).colored(LINE));
                }
            }
            (Some(Err(_)), Some(last), Some(pointer)) => {
                out.push(path(vec![last, pointer], true).colored(OverlayColor::Error));
            }
            _ => {}
        }
        let clicks = self.legs.iter().filter_map(|leg| leg.last()).map(at);
        out.extend(clicks.map(|p| dot(p, LINE)));
        out
    }
}

/// How far `p` shows from the pointer, in pixels.
fn apart(pointer: &Pointer, p: &Point3) -> f64 {
    let places = pointer.on_screen(p).zip(pointer.on_screen(&pointer.at));
    places.map_or(f64::INFINITY, |([x, y], [px, py])| (x - px).hypot(y - py))
}

impl Slice {
    /// Puts the plane through the line from the first point to the pointer and the line of
    /// sight. Its front lies to the left of the way the line was drawn.
    fn follow(
        &mut self,
        pointer: &Pointer,
        center: &Point3,
        inverse: &Matrix,
        mirrored: bool,
        settings: &mut Map<String, Value>,
    ) {
        let Some(first) = self.first else {
            return;
        };
        self.second = Some(pointer.at);
        self.drawn = apart(pointer, &first) >= LEAST_LINE;
        if !self.drawn {
            return;
        }
        // On both lines of sight the place beside the middle of the object, where it is exact.
        let beside = |p: &Point3| {
            let (start, sight, _) = pointer.sight(p)?;
            Some((start + sight * (center - start).dot(&sight), sight))
        };
        let (Some((a, sight)), Some((b, _))) = (beside(&first), beside(&pointer.at)) else {
            return;
        };
        let own = inverse.point(&a);
        let normal = (inverse.point(&b) - own).cross(&inverse.vector(&sight));
        let Some(normal) = normal.try_normalize(0.0) else {
            return;
        };
        let normal = if mirrored { -normal } else { normal };
        // The place of the plane nearest to the middle, whatever part of the line was drawn.
        let center = inverse.point(center);
        let point = center - normal * (center - own).dot(&normal);
        settings.insert("point".into(), json!([point.x, point.y, point.z]));
        settings.insert("normal".into(), json!([normal.x, normal.y, normal.z]));
    }
}

impl Cut {
    /// How many clicks can be taken back.
    pub fn clicks(&self) -> usize {
        match &self.line {
            Line::Knife(knife) => knife.legs.len(),
            Line::Slice(slice) => usize::from(slice.first.is_some()),
        }
    }

    /// The message identifier of what to do now.
    pub fn prompt(&self) -> &'static str {
        let message = match (&self.line, self.clicks()) {
            (Line::Knife(_), 0) => KNIFE_FIRST,
            (Line::Knife(_), _) => KNIFE_NEXT,
            (Line::Slice(_), 0) => SLICE_FIRST,
            (Line::Slice(_), _) => SLICE_NEXT,
        };
        message.message_id
    }

    /// The options of the strip before those that end the tool.
    pub fn options(&self) -> Vec<OptionControl> {
        let back = OptionControl {
            id: BACK.into(),
            label: BACK_LABEL.message_id.into(),
            shortcut: None,
            tooltip: None,
            selected: false,
        };
        vec![back]
    }

    pub fn overlays(&self) -> Vec<ProductOverlay> {
        match &self.line {
            Line::Knife(knife) => knife.overlays(),
            Line::Slice(Slice { first, second, .. }) => {
                let line = first.zip(*second).map(|(first, second)| {
                    let points = vec![first, second];
                    let dashed = false;
                    ProductOverlay::Path { points, dashed }
                });
                let dot = first.map(|p| mark(p, "\u{25cf}", 10.0));
                let parts = line.into_iter().chain(dot);
                parts.map(|o| o.colored(LINE)).collect()
            }
        }
    }

    /// Whether Enter has nothing to take.
    pub fn is_idle(&self) -> bool {
        matches!(&self.line, Line::Knife(knife) if knife.legs.is_empty())
    }

    /// Shows `object` as it is while it is cut, without its modifiers. The knife has no other
    /// result to show before it is taken than its path.
    pub fn show(&self, object: ObjectId, live: &Live) -> Option<Result<()>> {
        if live.edited().is_none() {
            live.set_edited(Some(Edited {
                object,
                mode: Mode::Object,
                picked: Selection::default(),
            }));
        }
        match &self.line {
            Line::Knife(knife) => Some(knife.problem.map_or(Ok(()), |code| Err(Error::new(code)))),
            Line::Slice(_) => None,
        }
    }
}

impl Session {
    /// Lets the pointer draw the line of the tool: whether it has one.
    pub fn start_line(&mut self) -> bool {
        let Subject::Mesh {
            tool,
            object,
            base,
            world,
            inverse,
            ..
        } = &self.subject
        else {
            return false;
        };
        let line = match tool.command.as_str() {
            KNIFE => {
                let knife = Knife::new(*object, base, *world, *inverse);
                // A click snaps to what is near on the screen, so the command only has to join
                // what is one place: less on a small object.
                let snap = (knife.size * 1.0e-4).min(0.001);
                self.settings.insert("snap".into(), json!(snap));
                Line::Knife(Box::new(knife))
            }
            SLICE => Line::Slice(Slice::default()),
            _ => return false,
        };
        let pressed = false;
        self.cut = Some(Cut { line, pressed });
        true
    }

    /// Brings the drawn line to the pointer: whether the tool draws one.
    pub fn draw_to(&mut self, pointer: &Pointer) -> bool {
        match self.cut.as_mut().map(|cut| &mut cut.line) {
            Some(Line::Knife(knife)) => knife.follow(pointer),
            Some(Line::Slice(slice)) => {
                if let Subject::Mesh { world, inverse, .. } = &self.subject {
                    let mirrored = world.is_mirrored();
                    slice.follow(pointer, &self.center, inverse, mirrored, &mut self.settings);
                }
            }
            None => return false,
        }
        true
    }

    /// Draws with the pointer: whether the line is complete. `None` when the event is not for
    /// the line.
    pub fn draw(&mut self, event: &PointerEvent, pointer: &Pointer) -> Option<bool> {
        let cut = self.cut.as_mut()?;
        let primary = event.button == Some(PointerButton::Primary);
        match event.kind {
            // The line follows once in a frame, before it is shown.
            PointerKind::Move => Some(false),
            PointerKind::Press if primary => {
                cut.pressed = true;
                if let Line::Slice(slice) = &mut cut.line {
                    slice.first.get_or_insert(pointer.at);
                }
                Some(false)
            }
            PointerKind::Release if primary => {
                let pressed = std::mem::take(&mut cut.pressed);
                self.draw_to(pointer);
                match self.cut.as_mut().map(|cut| &mut cut.line) {
                    Some(Line::Knife(knife)) => {
                        if pressed {
                            knife.click();
                            knife.write(&mut self.settings);
                        }
                        Some(false)
                    }
                    Some(Line::Slice(slice)) => Some(pressed && slice.drawn),
                    None => None,
                }
            }
            _ => None,
        }
    }

    /// Takes back the last click of the line.
    pub fn draw_back(&mut self) {
        match self.cut.as_mut().map(|cut| &mut cut.line) {
            Some(Line::Knife(knife)) => {
                knife.legs.pop();
                knife.next = None;
                knife.problem = None;
                knife.write(&mut self.settings);
            }
            Some(Line::Slice(slice)) => {
                *slice = Slice::default();
                for name in ["point", "normal"] {
                    self.settings.remove(name);
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]

    use arc_base::Limits;
    use arc_base::id::Identifier;
    use arc_geom::view::ViewFrame;
    use arc_ui::ViewProjection;
    use arc_ui::egui::Modifiers;
    use meshbuilder_commands::tools::tools;
    use meshbuilder_model::ComponentId;
    use meshbuilder_model::operation::Changed;
    use meshbuilder_model::primitive::Primitive;
    use meshbuilder_model::transform::Placement;

    use super::*;

    /// A perspective and a parallel view of `target`.
    fn views(target: Point3) -> [ViewProjection; 2] {
        [
            Projection::Perspective { vertical_fov: 0.8 },
            Projection::Orthographic { height: 9.0 },
        ]
        .map(|projection| {
            let eye = target + Vector3::new(4.0, -7.0, 5.0);
            let camera = ViewFrame::new(eye, target, Vector3::z(), projection, 0.1, 100.0);
            ViewProjection::new(camera.unwrap(), 1000, 700)
        })
    }

    /// Placements with a move, a turn and different scales; the second one mirrors.
    fn worlds() -> [Matrix; 2] {
        [Vector3::new(1.0, 1.4, 0.6), Vector3::new(-0.8, 1.0, 1.2)].map(|scale| {
            Placement {
                translation: Point3::new(30.0, -4.0, 2.0),
                rotation: Vector3::new(0.3, -0.2, 0.7),
                scale,
            }
            .matrix()
        })
    }

    fn cube() -> PolyMesh {
        let size = 2.0;
        let cube = Primitive::Box {
            width: size,
            depth: size,
            height: size,
        };
        cube.mesh(1, &Limits::DEFAULT).unwrap()
    }

    fn start(command: &str, mesh: PolyMesh, world: Matrix) -> Session {
        let tool = tools().into_iter().find(|t| t.command == command).unwrap();
        let Value::Object(settings) = tool.defaults.clone() else {
            panic!("no settings")
        };
        let subject = Subject::Mesh {
            tool,
            object: ObjectId::from_u128(1),
            mesh: ObjectId::from_u128(2),
            base: Arc::new(mesh),
            picked: Selection::default(),
            inverse: world.inverse().unwrap(),
            world,
        };
        let center = world.point(&Point3::origin());
        let axes = [Vector3::x(), Vector3::y(), Vector3::z()];
        let mut session = Session::new(subject, None, settings, center, Vector3::z(), axes);
        assert!(session.start_line());
        session
    }

    /// The pointer over `p` of the object, `aside` pixels to the right and down.
    fn over(view: &ViewProjection, world: &Matrix, p: Point3, aside: [f64; 2]) -> Pointer {
        let [x, y] = view.model_to_pixel(&world.point(&p)).unwrap();
        Pointer {
            camera: *view.frame(),
            at: view.pixel_to_model([x + aside[0], y + aside[1]]).unwrap(),
            pixels_per_unit: view.pixels_per_unit().unwrap(),
            through: false,
        }
    }

    fn click(session: &mut Session, pointer: &Pointer) -> bool {
        let done = [PointerKind::Press, PointerKind::Release].map(|kind| {
            let event = PointerEvent {
                kind,
                button: Some(PointerButton::Primary),
                modifiers: Modifiers::NONE,
                pixel: [0.0; 2],
                model: Some(pointer.at),
                pixels_per_unit: Some(pointer.pixels_per_unit),
            };
            session.draw(&event, pointer).unwrap()
        });
        done[1]
    }

    fn knife(session: &Session) -> &Knife {
        match &session.cut.as_ref().unwrap().line {
            Line::Knife(knife) => knife,
            Line::Slice(_) => panic!("a slice"),
        }
    }

    fn result(session: &Session) -> Changed {
        let Subject::Mesh {
            tool, base, picked, ..
        } = &session.subject
        else {
            panic!("no mesh")
        };
        let settings = Value::Object(session.settings.clone());
        let made = tool.preview(&settings, base, picked, 1, &Limits::DEFAULT);
        made.unwrap()
    }

    fn assert_closed(mesh: &PolyMesh) {
        assert!(Links::of(mesh).edges.values().all(|f| f.len() == 2));
    }

    /// How far `p` shows from the line on the screen from `a` to `b`, in pixels.
    fn off_line(view: &ViewProjection, [a, b, p]: [Point3; 3]) -> f64 {
        let [a, b, p] = [a, b, p].map(|p| view.model_to_pixel(&p).unwrap());
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        ((p[0] - a[0]) * y - (p[1] - a[1]) * x).abs() / x.hypot(y)
    }

    #[test]
    fn a_line_between_two_faces_passes_their_edge_straight_on_the_screen() {
        for world in worlds() {
            for view in views(world.point(&Point3::origin())) {
                let mut session = start(KNIFE, cube(), world);
                let mut seen = 0;
                let sides = [0, 1, 2].map(|axis| {
                    [1.0, -1.0].map(|side| {
                        let mut p = Point3::new(0.2, 0.3, 0.4);
                        p[axis] = side;
                        p
                    })
                });
                let faces: Vec<Point3> = sides
                    .into_iter()
                    .flatten()
                    .filter(|p| {
                        let place = knife(&session).place(&over(&view, &world, *p, [0.0; 2]));
                        place.is_some_and(|place| (place.at - p).norm() < 1e-9)
                    })
                    .collect();
                assert!(faces.len() > 1, "two or three sides of a box are in sight");
                for i in 1..faces.len() {
                    let [a, b] = [faces[i - 1], faces[i]];
                    click(&mut session, &over(&view, &world, a, [0.0; 2]));
                    click(&mut session, &over(&view, &world, b, [0.0; 2]));
                    assert_eq!(knife(&session).problem, None);
                    let path: Vec<Place> = knife(&session).legs.concat();
                    let [first, edge, last] = path[..] else {
                        // Through a third face: a corner is in between.
                        session.draw_back();
                        session.draw_back();
                        continue;
                    };
                    seen += 1;
                    assert!((first.at - a).norm() < 1e-9 && (last.at - b).norm() < 1e-9);
                    let on = edge.at.iter().filter(|c| (c.abs() - 1.0).abs() < 1e-9);
                    assert_eq!(on.count(), 2, "{:?}", edge.at);
                    let ends = [a, b, edge.at].map(|p| world.point(&p));
                    assert!(off_line(&view, ends) < 1e-6);
                    let made = result(&session);
                    assert_closed(&made.mesh);
                    assert_eq!(made.picked.edges.len(), 2);
                    // Backspace takes the click with its crossing.
                    session.draw_back();
                    assert_eq!(session.settings["points"].as_array().unwrap().len(), 1);
                    session.draw_back();
                    assert!(session.is_idle());
                }
                assert!(seen > 0);
            }
        }
    }

    #[test]
    fn a_click_snaps_to_a_vertex_then_to_an_edge_and_the_first_click_closes_the_path() {
        let world = worlds()[0];
        for view in views(world.point(&Point3::origin())) {
            let mut session = start(KNIFE, cube(), world);
            let top = |x, y| Point3::new(x, y, 1.0);
            let spot = |session: &Session, p, aside| {
                let place = knife(session).place(&over(&view, &world, p, aside));
                place.map(|place| (place.at, place.spot))
            };
            let (at, found) = spot(&session, top(1.0, -1.0), [3.0, 3.0]).unwrap();
            assert!(matches!(found, Spot::Vertex(_)) && (at - top(1.0, -1.0)).norm() < 1e-9);
            let (at, found) = spot(&session, top(1.0, 0.1), [4.0, 0.0]).unwrap();
            assert!(matches!(found, Spot::Edge(_)), "{found:?}");
            assert!((at.x - 1.0).abs() < 1e-9 && (at.z - 1.0).abs() < 1e-9);
            let (_, found) = spot(&session, top(0.0, 0.0), [0.0; 2]).unwrap();
            assert!(matches!(found, Spot::Face(_)));
            // Corners behind the box are hidden: a click falls on what is before them.
            let corners =
                (0..8).map(|i| [1, 2, 4].map(|bit| if i & bit == 0 { -1.0 } else { 1.0 }));
            let snapped = corners.filter(|corner| {
                let found = spot(&session, Point3::from(*corner), [0.0; 2]);
                matches!(found, Some((_, Spot::Vertex(_))))
            });
            assert!((6..8).contains(&snapped.count()));

            for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (0.0, 0.6)] {
                click(&mut session, &over(&view, &world, top(x, y), [0.0; 2]));
            }
            click(
                &mut session,
                &over(&view, &world, top(-0.5, -0.5), [4.0, 4.0]),
            );
            let path = knife(&session).legs.concat();
            assert_eq!((path.len(), path[0]), (4, path[3]));
            assert_closed(&result(&session).mesh);
        }
    }

    #[test]
    fn a_line_that_leaves_the_surface_adds_nothing_and_says_so() {
        // Two squares with a gap between them.
        let points = [
            [-2.0, -1.0],
            [-1.0, -1.0],
            [-1.0, 1.0],
            [-2.0, 1.0],
            [1.0, -1.0],
            [2.0, -1.0],
            [2.0, 1.0],
            [1.0, 1.0],
        ];
        let vertices = points.iter().map(|[x, y]| Point3::new(*x, *y, 0.0));
        let vertices: Vec<_> = (0..).map(ComponentId).zip(vertices).collect();
        let faces = [vec![0, 1, 2, 3], vec![4, 5, 6, 7]];
        let faces = (100..).map(ComponentId).zip(faces).collect();
        let mesh = PolyMesh::new(vertices, faces, &Limits::DEFAULT).unwrap();
        // Seen from above and, turned over, from below.
        let over_turned = Matrix::rotation(Point3::origin(), Vector3::x(), std::f64::consts::PI);
        for world in [Matrix::identity(), over_turned] {
            for view in views(Point3::origin()) {
                let at = |x| over(&view, &world, Point3::new(x, 0.1, 0.0), [0.0; 2]);
                let mut session = start(KNIFE, mesh.clone(), world);
                click(&mut session, &at(0.0));
                assert_eq!(knife(&session).problem, Some(codes::CUT_OFF_SURFACE));
                click(&mut session, &at(-1.8));
                assert_eq!(knife(&session).problem, None);
                click(&mut session, &at(1.5));
                assert_eq!(knife(&session).problem, Some(codes::CUT_LEAVES_SURFACE));
                assert_eq!(session.cut.as_ref().unwrap().clicks(), 1);
                click(&mut session, &at(-1.2));
                assert_eq!(knife(&session).problem, None);
                assert_eq!(result(&session).picked.edges.len(), 1);
            }
        }
    }

    #[test]
    fn a_line_over_a_sphere_passes_every_edge_and_the_pole() {
        let sphere = Primitive::Sphere {
            radius: 1.5,
            segments: 16,
            rings: 8,
        };
        let sphere = sphere.mesh(1, &Limits::DEFAULT).unwrap();
        for world in worlds() {
            for view in views(world.point(&Point3::origin())) {
                let mut session = start(KNIFE, sphere.clone(), world);
                let right = view.frame().right() * 0.9;
                let up = view.frame().up() * 0.4;
                let center = world.point(&Point3::origin());
                let inverse = world.inverse().unwrap();
                for p in [center - right, center + right + up, center - up] {
                    let own = inverse.point(&p);
                    click(&mut session, &over(&view, &world, own, [0.0; 2]));
                    assert_eq!(knife(&session).problem, None);
                }
                assert!(knife(&session).legs[1].len() > 4);
                assert_closed(&result(&session).mesh);
                // Over the pole when it is in sight.
                let mut session = start(KNIFE, sphere.clone(), world);
                let pole = Point3::new(0.0, 0.0, 1.5);
                let place = knife(&session).place(&over(&view, &world, pole, [0.0; 2]));
                if !matches!(place, Some(p) if matches!(p.spot, Spot::Vertex(_))) {
                    continue;
                }
                click(&mut session, &over(&view, &world, pole, [0.0; 2]));
                for aside in [[60.0, 0.0], [-60.0, 0.0]] {
                    click(&mut session, &over(&view, &world, pole, aside));
                    assert_eq!(knife(&session).problem, None);
                }
                assert_closed(&result(&session).mesh);
            }
        }
    }

    #[test]
    fn a_slice_goes_along_the_drawn_line_and_keeps_its_left_side_in_front() {
        for world in worlds() {
            for view in views(world.point(&Point3::origin())) {
                let mut session = start(SLICE, cube(), world);
                let middle = over(&view, &world, Point3::origin(), [0.0; 2]);
                let [from, to] = [[-200.0, 60.0], [180.0, -20.0]].map(|aside| Pointer {
                    ..over(&view, &world, Point3::origin(), aside)
                });
                assert!(!click(&mut session, &from), "one end is no line");
                assert!(!click(&mut session, &from), "nor is the same place twice");
                assert!(click(&mut session, &to));
                let made = result(&session);
                assert_closed(&made.mesh);
                let ids: Vec<ComponentId> = made.picked.edges.iter().flatten().copied().collect();
                assert!(ids.len() >= 6);
                for (id, p) in made.mesh.vertices() {
                    if ids.contains(id) {
                        assert!(off_line(&view, [from.at, to.at, world.point(p)]) < 1e-6);
                    }
                }
                session.settings.insert("keep".into(), json!("front"));
                let front = result(&session).mesh;
                assert_closed(&front);
                // Drawn to the right, the left side is the upper one.
                let [_, limit] = view.model_to_pixel(&middle.at).unwrap();
                let below = front.vertices().iter().filter(|(_, p)| {
                    let [_, y] = view.model_to_pixel(&world.point(p)).unwrap();
                    y > limit + 61.0
                });
                assert_eq!(below.count(), 0);
                session.draw_back();
                assert!(!session.settings.contains_key("point"));
                assert_closed(&result(&session).mesh);
            }
        }
    }
}
