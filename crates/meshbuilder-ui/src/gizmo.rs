//! The handles in the middle of what is picked: arrows that move it, rings that turn it or bars
//! that scale it, and where the pointer is on a line, a plane or a circle through that middle.

use std::f64::consts::TAU;

use arc_base::math::{Point3, Vector3};
use arc_ui::ProductOverlay;
use arc_ui::hooks::{HAlign, LabelSize, OverlayColor, VAlign};

use crate::pick::{APERTURE, Pointer, nearest};

/// The length of an arrow and the radius of a ring in pixels.
const LENGTH: f64 = 80.0;
/// The radius of the ring that turns about the line of sight, in pixels.
const OUTER: f64 = 96.0;
/// Where an arrow starts, in pixels from the middle; nearer to it the dot is grabbed.
const GAP: f64 = 12.0;
/// The size of the letters at the ends of the arrows and of the dot, in points.
const TEXT: f32 = 14.0;
/// The straight parts a ring is drawn with.
const PARTS: u32 = 48;
/// The least square of the sine between an axis and the line of sight: an axis seen from its end
/// has no direction to drag in.
const LEAST_SINE_SQUARE: f64 = 1.0e-3;

/// What a drag does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Verb {
    /// Moves.
    #[default]
    Move,
    /// Turns.
    Rotate,
    /// Scales.
    Scale,
}

/// A handle: what it does, and along or about which axis; the dot in the middle and the outer
/// ring have none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Handle {
    /// What it does.
    pub verb: Verb,
    /// The axis, 0 to 2.
    pub axis: Option<usize>,
}

/// The letters and colors of the axes.
// shortcut: fixed colors that show on the dark and the light theme, use the axis colors of the
// theme when overlays can name them.
pub(crate) const AXES: [(&str, [u8; 4]); 3] = [
    ("X", [214, 72, 72, 255]),
    ("Y", [58, 152, 84, 255]),
    ("Z", [66, 118, 222, 255]),
];

/// The set of handles where it stands.
#[derive(Debug, Clone, Copy)]
pub struct Gizmo {
    /// What the handles do.
    pub verb: Verb,
    /// The middle.
    pub center: Point3,
    /// The unit vectors of the axes.
    pub axes: [Vector3; 3],
}

impl Gizmo {
    /// The points of a handle, joined by straight lines; none for the dot, and none where the
    /// camera does not see the middle.
    fn outline(&self, pointer: &Pointer, axis: Option<usize>) -> Vec<Point3> {
        let Some(pixel) = pointer.pixel_at(&self.center) else {
            return Vec::new();
        };
        let direction = axis.and_then(|a| self.axes.get(a)).copied();
        if self.verb == Verb::Rotate {
            let normal = direction.unwrap_or_else(|| pointer.camera.forward());
            let radius = if axis.is_some() { LENGTH } else { OUTER } * pixel;
            return circle(self.center, normal, radius);
        }
        direction.map_or_else(Vec::new, |d| {
            vec![
                self.center + d * (GAP * pixel),
                self.center + d * (LENGTH * pixel),
            ]
        })
    }

    /// The handle under the pointer.
    #[must_use]
    pub fn at(&self, pointer: &Pointer) -> Option<Handle> {
        let cursor = pointer.on_screen(&pointer.at)?;
        let beside = |p: &Point3| {
            let [x, y] = pointer.on_screen(p)?;
            Some([x - cursor[0], y - cursor[1]])
        };
        let handle = |axis| Handle {
            verb: self.verb,
            axis,
        };
        let [x, y] = beside(&self.center)?;
        if self.verb != Verb::Rotate && x.hypot(y) <= GAP {
            return Some(handle(None));
        }
        let distance = |axis| {
            let outline = self.outline(pointer, axis);
            let shown = outline.iter().filter_map(beside).collect::<Vec<_>>();
            let parts = shown.iter().zip(shown.iter().skip(1));
            parts.map(|(a, b)| nearest(*a, *b).0).reduce(f64::min)
        };
        [Some(0), Some(1), Some(2), None]
            .into_iter()
            .filter_map(|axis| Some((distance(axis)?, axis)))
            .filter(|(distance, _)| *distance <= APERTURE)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, axis)| handle(axis))
    }

    /// The handles as the viewport shows them; the one under the pointer stands out.
    #[must_use]
    pub fn overlays(&self, pointer: &Pointer, hot: Option<Handle>) -> Vec<ProductOverlay> {
        let mut out = Vec::new();
        let is_hot = |axis| hot.is_some_and(|h| h.axis == axis);
        let mut show = |axis: Option<usize>, letter: &str, color: OverlayColor| {
            let color = if is_hot(axis) {
                OverlayColor::Warning
            } else {
                color
            };
            let outline = self.outline(pointer, axis);
            let Some(end) = outline.last().copied() else {
                return;
            };
            if self.verb == Verb::Rotate {
                let path = ProductOverlay::Path {
                    points: outline,
                    dashed: false,
                };
                out.push(path.colored(color));
                return;
            }
            let from = outline.first().copied().unwrap_or(end);
            out.push(ProductOverlay::Line { from, to: end }.colored(color));
            if self.verb == Verb::Scale {
                out.push(mark(end, "\u{25a0}", TEXT).colored(color));
            }
            out.push(mark(end + (end - from) * 0.2, letter, TEXT).colored(color));
        };
        for (index, (letter, color)) in AXES.into_iter().enumerate() {
            show(Some(index), letter, OverlayColor::Rgba(color));
        }
        if self.verb == Verb::Rotate {
            show(None, "", OverlayColor::Ink);
        } else {
            let color = if is_hot(None) {
                OverlayColor::Warning
            } else {
                OverlayColor::Ink
            };
            out.push(mark(self.center, "\u{25cf}", TEXT).colored(color));
        }
        out
    }
}

/// The points of a circle about `normal`, the first one again at the end.
fn circle(center: Point3, normal: Vector3, radius: f64) -> Vec<Point3> {
    let least = normal.iamin();
    let mut beside = Vector3::zeros();
    beside[least] = 1.0;
    let Some(u) = normal.cross(&beside).try_normalize(0.0) else {
        return Vec::new();
    };
    let v = normal.cross(&u);
    (0..=PARTS)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(PARTS)).sin_cos();
            center + (u * cos + v * sin) * radius
        })
        .collect()
}

/// Where the pointer is on the line through `center` along the unit vector `axis`, as the way
/// from `center`; `None` when the line is seen from its end.
#[must_use]
pub fn along(pointer: &Pointer, center: &Point3, axis: &Vector3) -> Option<f64> {
    let (eye, sight, _) = pointer.sight(&pointer.at)?;
    let to_center = center - eye;
    // The place of the axis nearest to the line of sight.
    let cosine = axis.dot(&sight);
    let sine_square = 1.0 - cosine * cosine;
    if sine_square < LEAST_SINE_SQUARE {
        return None;
    }
    let way = (cosine * sight.dot(&to_center) - axis.dot(&to_center)) / sine_square;
    way.is_finite().then_some(way)
}

/// Where the pointer is on the plane through `center` with the unit normal `normal`, as the way
/// from `center`; `None` when the plane is seen from its side.
#[must_use]
pub fn across(pointer: &Pointer, center: &Point3, normal: &Vector3) -> Option<Vector3> {
    let (eye, sight, _) = pointer.sight(&pointer.at)?;
    let cosine = sight.dot(normal);
    if cosine.abs() < LEAST_SINE_SQUARE {
        return None;
    }
    let to_center = center - eye;
    let way = sight * (to_center.dot(normal) / cosine) - to_center;
    way.iter().all(|c| c.is_finite()).then_some(way)
}

/// Where the pointer is around `center` on the screen: the distance in pixels and the angle
/// counterclockwise from the right.
#[must_use]
pub fn around(pointer: &Pointer, center: &Point3) -> Option<(f64, f64)> {
    let ([x, y], [cx, cy]) = (pointer.on_screen(&pointer.at)?, pointer.on_screen(center)?);
    Some(((x - cx).hypot(y - cy), (y - cy).atan2(x - cx)))
}

/// A text of fixed size on the point `at`.
pub(crate) fn mark(at: Point3, text: &str, size: f32) -> ProductOverlay {
    ProductOverlay::AnchoredLabel {
        at,
        text: text.into(),
        horizontal: HAlign::Center,
        vertical: VAlign::Middle,
        rotation: 0.0,
        size: LabelSize::Points(size),
        plate: false,
    }
}
