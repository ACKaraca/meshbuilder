//! The handles that move the picked components: an arrow along each axis of the scene and a dot
//! in the middle that moves in the plane of the view.

use arc_base::math::{Point3, Vector3};
use arc_ui::ProductOverlay;
use arc_ui::hooks::{HAlign, LabelSize, OverlayColor, VAlign};

use crate::pick::{APERTURE, Pointer, nearest};

/// The length of an arrow in pixels.
const LENGTH: f64 = 80.0;
/// Where an arrow starts, in pixels from the middle; nearer to it the dot is grabbed.
const GAP: f64 = 12.0;
/// The size of the letters at the ends of the arrows and of the dot, in points.
const TEXT: f32 = 14.0;
/// The least square of the sine between an axis and the line of sight: an axis seen from its end
/// has no direction to drag in.
const LEAST_SINE_SQUARE: f64 = 1.0e-3;

/// A part of the handles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// The arrow along X.
    X,
    /// The arrow along Y.
    Y,
    /// The arrow along Z.
    Z,
    /// The dot in the middle.
    View,
}

/// The arrows with their letters and colors.
// shortcut: fixed colors that show on the dark and the light theme, use the axis colors of the
// theme when overlays can name them.
const ARROWS: [(Handle, &str, [u8; 4]); 3] = [
    (Handle::X, "X", [214, 72, 72, 255]),
    (Handle::Y, "Y", [58, 152, 84, 255]),
    (Handle::Z, "Z", [66, 118, 222, 255]),
];

impl Handle {
    fn axis(self) -> Option<Vector3> {
        match self {
            Self::X => Some(Vector3::x()),
            Self::Y => Some(Vector3::y()),
            Self::Z => Some(Vector3::z()),
            Self::View => None,
        }
    }

    /// The handle of the set at `center` under the pointer.
    #[must_use]
    pub fn at(pointer: &Pointer, center: &Point3) -> Option<Self> {
        let cursor = pointer.on_screen(&pointer.at)?;
        let beside = |p: &Point3| {
            let [x, y] = pointer.on_screen(p)?;
            Some([x - cursor[0], y - cursor[1]])
        };
        let [x, y] = beside(center)?;
        if x.hypot(y) <= GAP {
            return Some(Self::View);
        }
        ARROWS
            .iter()
            .filter_map(|(handle, _, _)| {
                let [from, to] = handle.arrow(pointer, center)?;
                let (distance, _) = nearest(beside(&from)?, beside(&to)?);
                (distance <= APERTURE).then_some((distance, *handle))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, handle)| handle)
    }

    /// The ends of the arrow; `None` for the dot.
    fn arrow(self, pointer: &Pointer, center: &Point3) -> Option<[Point3; 2]> {
        let axis = self.axis()? * pointer.pixel_at(center)?;
        Some([center + axis * GAP, center + axis * LENGTH])
    }

    /// Where the pointer is on this handle, as the way from `center`; `None` when the line of
    /// sight gives no place on it.
    #[must_use]
    pub fn way(self, pointer: &Pointer, center: &Point3) -> Option<Vector3> {
        let (eye, sight, _) = pointer.sight(&pointer.at)?;
        let to_center = center - eye;
        let way = if let Some(axis) = self.axis() {
            // The place of the axis nearest to the line of sight.
            let cosine = axis.dot(&sight);
            let sine_square = 1.0 - cosine * cosine;
            if sine_square < LEAST_SINE_SQUARE {
                return None;
            }
            axis * ((cosine * sight.dot(&to_center) - axis.dot(&to_center)) / sine_square)
        } else {
            let normal = pointer.camera.forward();
            sight * (to_center.dot(&normal) / sight.dot(&normal)) - to_center
        };
        way.iter().all(|c| c.is_finite()).then_some(way)
    }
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

/// The handles at `center` as the viewport shows them; only `active` while it is dragged.
#[must_use]
pub fn overlays(pointer: &Pointer, center: &Point3, active: Option<Handle>) -> Vec<ProductOverlay> {
    let shown = |handle: Handle| active.is_none_or(|a| a == handle);
    let mut out = Vec::new();
    for (handle, letter, color) in ARROWS {
        if shown(handle)
            && let Some([from, to]) = handle.arrow(pointer, center)
        {
            let color = OverlayColor::Rgba(color);
            let tip = to + (to - from) * 0.12;
            out.push(ProductOverlay::Line { from, to }.colored(color));
            out.push(mark(tip, letter, TEXT).colored(color));
        }
    }
    if shown(Handle::View) {
        out.push(mark(*center, "\u{25cf}", TEXT).colored(OverlayColor::Ink));
    }
    out
}
