//! The handles follow the pointer: a drag along an arrow gives the way along its axis.

#![allow(clippy::unwrap_used, reason = "tests")]

use arc_base::math::{Point3, Vector3};
use arc_geom::view::{Projection, ViewFrame};
use arc_ui::ViewProjection;
use meshbuilder_ui::gizmo::Handle;
use meshbuilder_ui::pick::Pointer;

fn at(view: &ViewProjection, [x, y]: [f64; 2]) -> Pointer {
    Pointer {
        camera: *view.frame(),
        at: view.pixel_to_model([x, y]).unwrap(),
        pixels_per_unit: view.pixels_per_unit().unwrap(),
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
        for (handle, axis) in [
            (Handle::X, Vector3::x()),
            (Handle::Y, Vector3::y()),
            (Handle::Z, Vector3::z()),
        ] {
            let grab = at(&view, pixel(&(center + axis * 0.3)));
            assert_eq!(Handle::at(&grab, &center), Some(handle));
            let from = handle.way(&grab, &center).unwrap();
            let to = at(&view, pixel(&(center + axis * -1.1)));
            let way = handle.way(&to, &center).unwrap() - from;
            assert!((way - axis * -1.4).norm() < 1e-6, "{handle:?} {way}");
        }
        let dot = at(&view, middle);
        assert_eq!(Handle::at(&dot, &center), Some(Handle::View));
        let aside = at(&view, [middle[0] + 200.0, middle[1] - 40.0]);
        assert_eq!(Handle::at(&aside, &center), None);
        let way = Handle::View.way(&aside, &center).unwrap();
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
    assert_eq!(Handle::Z.way(&pointer, &Point3::origin()), None);
}
