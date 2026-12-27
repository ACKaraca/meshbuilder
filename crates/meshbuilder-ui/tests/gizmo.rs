//! The handles follow the pointer: a drag along an arrow gives the way along its axis.

#![allow(clippy::unwrap_used, reason = "tests")]

use arc_base::math::{Point3, Vector3};
use arc_geom::view::{Projection, ViewFrame};
use arc_ui::ViewProjection;
use meshbuilder_ui::gizmo::{Gizmo, Handle, Verb, across, along};
use meshbuilder_ui::pick::Pointer;

fn at(view: &ViewProjection, [x, y]: [f64; 2]) -> Pointer {
    Pointer {
        camera: *view.frame(),
        at: view.pixel_to_model([x, y]).unwrap(),
        pixels_per_unit: view.pixels_per_unit().unwrap(),
        through: false,
    }
}

#[test]
fn a_drag_of_a_handle_follows_the_pointer_in_both_projections() {
    let center = Point3::new(0.4, -0.3, 0.2);
    for projection in [
        Projection::Perspective { vertical_fov: 0.8 },
        Projection::Orthographic { height: 6.0 },
    ] {
        let eye = Point3::new(3.0, -5.0, 4.0);
        let camera = ViewFrame::new(eye, Point3::origin(), Vector3::z(), projection, 0.1, 100.0);
        let view = ViewProjection::new(camera.unwrap(), 1000, 700);
        let pixel = |p: &Point3| view.model_to_pixel(p).unwrap();
        let middle = pixel(&center);
        let axes = [Vector3::x(), Vector3::y(), Vector3::z()];
        let gizmo = |verb| Gizmo { verb, center, axes };
        for (index, axis) in axes.into_iter().enumerate() {
            let handle = |verb| Handle {
                verb,
                axis: Some(index),
            };
            let grab = at(&view, pixel(&(center + axis * 0.3)));
            for verb in [Verb::Move, Verb::Scale] {
                assert_eq!(gizmo(verb).at(&grab), Some(handle(verb)));
            }
            let from = along(&grab, &center, &axis).unwrap();
            let to = at(&view, pixel(&(center + axis * -1.1)));
            let way = along(&to, &center, &axis).unwrap() - from;
            assert!((way + 1.4).abs() < 1e-6, "{index} {way}");
        }
        let dot = at(&view, middle);
        let middle_handle = gizmo(Verb::Move).at(&dot).unwrap();
        assert_eq!(middle_handle.axis, None);
        let aside = at(&view, [middle[0] + 200.0, middle[1] - 40.0]);
        assert_eq!(gizmo(Verb::Move).at(&aside), None);
        let way = across(&aside, &center, &view.frame().forward()).unwrap();
        assert!(way.dot(&view.frame().forward()).abs() < 1e-9);
        let [x, y] = pixel(&(center + way));
        assert!((x - middle[0] - 200.0).abs() < 1e-4 && (y - middle[1] + 40.0).abs() < 1e-4);
    }
    // Seen from its end an axis has no direction on the screen.
    let top = ViewFrame::new(
        Point3::new(0.0, 0.0, 5.0),
        Point3::origin(),
        Vector3::y(),
        Projection::Orthographic { height: 6.0 },
        0.1,
        100.0,
    );
    let view = ViewProjection::new(top.unwrap(), 1000, 700);
    let pointer = at(&view, [500.0, 350.0]);
    assert_eq!(along(&pointer, &Point3::origin(), &Vector3::z()), None);
}
