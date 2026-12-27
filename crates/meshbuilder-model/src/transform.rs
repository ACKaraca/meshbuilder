//! Placements: translation, rotation and scale, and the matrices they make.

use arc_base::math::{Matrix3, Point3, Vector3};
use arc_base::{Error, Result, Tolerance};

use crate::error::codes;

/// The placement of an object relative to its parent. A point is scaled, then rotated about the
/// X, the Y and the Z axis in this order, then moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// The translation in meters.
    pub translation: Point3,
    /// The rotation angles about X, Y and Z in radians.
    pub rotation: Vector3,
    /// The scale factors along X, Y and Z.
    pub scale: Vector3,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            translation: Point3::origin(),
            rotation: Vector3::zeros(),
            scale: Vector3::repeat(1.0),
        }
    }
}

/// An affine map of space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    linear: Matrix3,
    offset: Vector3,
}

impl Matrix {
    /// The map that changes nothing.
    #[must_use]
    pub fn identity() -> Self {
        Self {
            linear: Matrix3::identity(),
            offset: Vector3::zeros(),
        }
    }

    /// The map that takes the unit axes to `axes` and the origin to `offset`.
    #[must_use]
    pub fn new(axes: [Vector3; 3], offset: Vector3) -> Self {
        Self {
            linear: Matrix3::from_columns(&axes),
            offset,
        }
    }

    /// The map that moves by `way`.
    #[must_use]
    pub fn translation(way: Vector3) -> Self {
        Self {
            linear: Matrix3::identity(),
            offset: way,
        }
    }

    /// The map that turns by `angle` about the line through `pivot` along the unit vector
    /// `axis`, counterclockwise seen from its tip.
    #[must_use]
    pub fn rotation(pivot: Point3, axis: Vector3, angle: f64) -> Self {
        let (sin, cos) = angle.sin_cos();
        let turn =
            |v: Vector3| v * cos + axis.cross(&v) * sin + axis * (axis.dot(&v) * (1.0 - cos));
        let linear =
            Matrix3::from_columns(&[turn(Vector3::x()), turn(Vector3::y()), turn(Vector3::z())]);
        Self {
            linear,
            offset: pivot.coords - linear * pivot.coords,
        }
    }

    /// The image of a point.
    #[must_use]
    pub fn point(&self, p: &Point3) -> Point3 {
        Point3::from(self.linear * p.coords + self.offset)
    }

    /// The way `v`, which has a direction and a length but no place, in the outer coordinates.
    #[must_use]
    pub fn vector(&self, v: &Vector3) -> Vector3 {
        self.point(&Point3::from(*v)) - self.point(&Point3::origin())
    }

    /// The map that applies `inner` first and `self` after it.
    #[must_use]
    pub fn after(&self, inner: &Self) -> Self {
        Self {
            linear: self.linear * inner.linear,
            offset: self.linear * inner.offset + self.offset,
        }
    }

    /// Whether the map turns a left hand into a right hand.
    #[must_use]
    pub fn is_mirrored(&self) -> bool {
        self.linear.determinant() < 0.0
    }

    /// Whether every coefficient is a finite number.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.linear
            .iter()
            .chain(self.offset.iter())
            .all(|c| c.is_finite())
    }

    /// The bits of the coefficients, which tell two maps apart.
    pub(crate) fn bits(&self) -> [u64; 12] {
        let mut all = self.linear.iter().chain(self.offset.iter());
        std::array::from_fn(|_| all.next().map_or(0, |c| c.to_bits()))
    }

    /// The inverse map.
    ///
    /// # Errors
    /// `mb.model.transform_out_of_range` when the inverse is outside the range of numbers.
    pub fn inverse(&self) -> Result<Self> {
        let out_of_range = || Error::new(codes::TRANSFORM_OUT_OF_RANGE);
        let linear = self.linear.try_inverse().ok_or_else(out_of_range)?;
        let inverse = Self {
            linear,
            offset: -(linear * self.offset),
        };
        inverse
            .is_finite()
            .then_some(inverse)
            .ok_or_else(out_of_range)
    }
}

impl Placement {
    /// The matrix of the placement.
    #[must_use]
    pub fn matrix(&self) -> Matrix {
        let (sx, cx) = self.rotation.x.sin_cos();
        let (sy, cy) = self.rotation.y.sin_cos();
        let (sz, cz) = self.rotation.z.sin_cos();
        let rotation = Matrix3::new(
            cz * cy,
            cz * sy * sx - sz * cx,
            cz * sy * cx + sz * sx,
            sz * cy,
            sz * sy * sx + cz * cx,
            sz * sy * cx - cz * sx,
            -sy,
            cy * sx,
            cy * cx,
        );
        Matrix {
            linear: rotation * Matrix3::from_diagonal(&self.scale),
            offset: self.translation.coords,
        }
    }

    /// The placement whose matrix is `matrix`. A mirroring matrix gives a negative X scale.
    ///
    /// # Errors
    /// `mb.model.transform_sheared` when the axes of the matrix are not perpendicular within the
    /// angular tolerance, `mb.model.transform_out_of_range` when an axis has no length.
    pub fn from_matrix(matrix: &Matrix) -> Result<Self> {
        let axis = |i: usize| matrix.linear.column(i).into_owned();
        let mut scale = Vector3::new(axis(0).norm(), axis(1).norm(), axis(2).norm());
        if !matrix.is_finite() || scale.iter().any(|s| !s.is_normal()) {
            return Err(Error::new(codes::TRANSFORM_OUT_OF_RANGE));
        }
        if matrix.is_mirrored() {
            scale.x = -scale.x;
        }
        let (x, y, z) = (axis(0) / scale.x, axis(1) / scale.y, axis(2) / scale.z);
        let skew = x.dot(&y).abs().max(y.dot(&z).abs()).max(z.dot(&x).abs());
        if skew > Tolerance::DEFAULT.angular {
            return Err(Error::new(codes::TRANSFORM_SHEARED));
        }
        // At a quarter turn about Y the X and Z rotations share one axis; all of it goes to X.
        let cos_y = x.x.hypot(x.y);
        let rotation = if cos_y > Tolerance::DEFAULT.angular {
            Vector3::new(y.z.atan2(z.z), (-x.z).atan2(cos_y), x.y.atan2(x.x))
        } else {
            Vector3::new((-z.y).atan2(y.y), (-x.z).atan2(cos_y), 0.0)
        };
        Ok(Self {
            translation: Point3::from(matrix.offset),
            rotation,
            scale,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    fn close(a: &Matrix, b: &Matrix) -> bool {
        (a.linear - b.linear).norm() < 1e-9 && (a.offset - b.offset).norm() < 1e-9
    }

    #[test]
    fn rotations_apply_about_x_then_y_then_z() {
        let placement = Placement {
            rotation: Vector3::new(FRAC_PI_2, 0.0, FRAC_PI_2),
            ..Placement::default()
        };
        // About X, +Y goes to +Z; about Z it stays there.
        let p = placement.matrix().point(&Point3::new(0.0, 1.0, 0.0));
        assert!((p - Point3::new(0.0, 0.0, 1.0)).norm() < 1e-12, "{p}");
    }

    #[test]
    fn placements_are_recovered_from_their_matrices() {
        for rotation in [
            [0.0, 0.0, 0.0],
            [0.3, -0.7, 2.9],
            [1.0, FRAC_PI_2, 0.4],
            [-2.0, -FRAC_PI_2, 0.4],
        ] {
            for scale in [[1.0, 2.0, 3.0], [-1.0, 1.0, 0.5], [-1.0, -2.0, -3.0]] {
                let matrix = Placement {
                    translation: Point3::new(1.0, -2.0, 3.0),
                    rotation: rotation.into(),
                    scale: scale.into(),
                }
                .matrix();
                let back = Placement::from_matrix(&matrix).unwrap();
                assert!(close(&back.matrix(), &matrix), "{rotation:?} {scale:?}");
                let unit = matrix.after(&matrix.inverse().unwrap());
                assert!(close(&unit, &Matrix::identity()));
            }
        }
    }

    #[test]
    fn shear_is_refused() {
        let stretched = Placement {
            scale: Vector3::new(1.0, 3.0, 1.0),
            ..Placement::default()
        };
        let turned = Placement {
            rotation: Vector3::new(0.0, 0.0, 0.5),
            ..Placement::default()
        };
        let sheared = stretched.matrix().after(&turned.matrix());
        let error = Placement::from_matrix(&sheared).unwrap_err();
        assert_eq!(error.code(), "mb.model.transform_sheared");
    }
}
