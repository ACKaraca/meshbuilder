//! What a mesh knows about its faces and edges beyond their shape: material, shading and texture
//! coordinates of faces, and the marks of edges.
//!
//! Everything is kept by component identifier, and only for components that differ from the
//! default, so an operation that leaves a component in place leaves its attributes in place.

use std::collections::BTreeMap;

use arc_base::{Error, Limits, ObjectId, Result, id::Identifier};

use crate::error::codes;
use crate::identity::ComponentId;
use crate::mesh::Reader;

/// The name of the byte form of [`Attributes::encode`].
pub const ENCODING: &str = "meshbuilder.mesh_attributes";
/// The version of the byte form of [`Attributes::encode`].
pub const ENCODING_VERSION: u32 = 1;

/// How the light runs over a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Shading {
    /// Smooth where the neighboring face turns by a small angle.
    #[default]
    Auto = 0,
    /// Flat.
    Flat = 1,
    /// Smooth over every edge that is not marked sharp.
    Smooth = 2,
}

/// The attributes of a face.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FaceAttributes {
    /// The material; the one of the object when `None`.
    pub material: Option<ObjectId>,
    /// The shading.
    pub shading: Shading,
    /// The texture coordinates of the corners, by vertex; empty or one for every corner.
    pub uv: Vec<(ComponentId, [f64; 2])>,
}

/// The attributes of an edge.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeAttributes {
    /// Shading breaks at the edge.
    pub sharp: bool,
    /// Unwrapping cuts the surface at the edge.
    pub seam: bool,
    /// How far subdivision keeps the edge in place: 0 not at all, 1 entirely.
    pub crease: f64,
    /// The part of the width a bevel by weight gives the edge, 0 to 1.
    pub bevel: f64,
}

/// The attributes of a mesh.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Attributes {
    /// The faces that differ from the default.
    pub faces: BTreeMap<ComponentId, FaceAttributes>,
    /// The edges that differ from the default, by their two vertices, the smaller one first.
    pub edges: BTreeMap<[ComponentId; 2], EdgeAttributes>,
}

fn invalid() -> Error {
    Error::new(codes::MESH_INVALID).with_detail("reason", "attributes")
}

fn part(value: f64) -> Result<f64> {
    (0.0..=1.0)
        .contains(&value)
        .then_some(value)
        .ok_or_else(invalid)
}

/// The key of the edge between two vertices.
#[must_use]
pub fn edge_key([a, b]: [ComponentId; 2]) -> [ComponentId; 2] {
    [a.min(b), a.max(b)]
}

impl Attributes {
    /// Whether every component has the default attributes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty() && self.edges.is_empty()
    }

    /// The attributes of `face`.
    #[must_use]
    pub fn face(&self, face: ComponentId) -> FaceAttributes {
        self.faces.get(&face).cloned().unwrap_or_default()
    }

    /// The attributes of the edge between two vertices.
    #[must_use]
    pub fn edge(&self, edge: [ComponentId; 2]) -> EdgeAttributes {
        self.edges.get(&edge_key(edge)).copied().unwrap_or_default()
    }

    /// Sets the attributes of `face`.
    pub fn set_face(&mut self, face: ComponentId, attributes: FaceAttributes) {
        if attributes == FaceAttributes::default() {
            self.faces.remove(&face);
        } else {
            self.faces.insert(face, attributes);
        }
    }

    /// Sets the attributes of the edge between two vertices.
    pub fn set_edge(&mut self, edge: [ComponentId; 2], attributes: EdgeAttributes) {
        if attributes == EdgeAttributes::default() {
            self.edges.remove(&edge_key(edge));
        } else {
            self.edges.insert(edge_key(edge), attributes);
        }
    }

    /// The little-endian byte form: the counts of faces and edges (`u32`); per face its identifier
    /// (`u64`), its shading (`u8`), its material (`u128`, 0 for none), the number of its texture
    /// coordinates (`u32`) and each as vertex (`u64`) and two `f64`; per edge its vertices, its
    /// marks (`u8`, 1 sharp, 2 seam), its crease and its bevel weight (`f64`).
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
        let mut out = Vec::new();
        out.extend(count(self.faces.len()));
        out.extend(count(self.edges.len()));
        for (id, face) in &self.faces {
            out.extend(id.0.to_le_bytes());
            out.push(face.shading as u8);
            out.extend(face.material.map_or(0, |m| m.as_u128()).to_le_bytes());
            out.extend(count(face.uv.len()));
            for (vertex, [u, v]) in &face.uv {
                out.extend(vertex.0.to_le_bytes());
                out.extend(u.to_le_bytes());
                out.extend(v.to_le_bytes());
            }
        }
        for ([a, b], edge) in &self.edges {
            out.extend(a.0.to_le_bytes());
            out.extend(b.0.to_le_bytes());
            out.push(u8::from(edge.sharp) | u8::from(edge.seam) << 1);
            out.extend(edge.crease.to_le_bytes());
            out.extend(edge.bevel.to_le_bytes());
        }
        out
    }

    /// Reads the byte form of [`Attributes::encode`]. Nothing is allocated ahead of the bytes
    /// that fill it.
    ///
    /// # Errors
    /// `mb.model.mesh_invalid` for anything that is not such a form.
    pub fn decode(bytes: &[u8], limits: &Limits) -> Result<Self> {
        if bytes.len() as u64 > limits.array_length.saturating_mul(64) {
            return Err(Error::new(codes::LIMIT_EXCEEDED).with_arg("what", "attributes"));
        }
        let mut reader = Reader(bytes);
        let (faces, edges) = (reader.u32()?, reader.u32()?);
        let mut out = Self::default();
        for _ in 0..faces {
            let id = ComponentId(reader.u64()?);
            let shading = match reader.take::<1>()? {
                [0] => Shading::Auto,
                [1] => Shading::Flat,
                [2] => Shading::Smooth,
                _ => return Err(invalid()),
            };
            let material = u128::from_le_bytes(reader.take()?);
            let mut uv = Vec::new();
            for _ in 0..reader.u32()? {
                let vertex = ComponentId(reader.u64()?);
                let at = [f64::from_bits(reader.u64()?), f64::from_bits(reader.u64()?)];
                if !at.iter().all(|c| c.is_finite()) {
                    return Err(invalid());
                }
                uv.push((vertex, at));
            }
            let face = FaceAttributes {
                material: (material != 0).then(|| ObjectId::from_u128(material)),
                shading,
                uv,
            };
            if out.faces.insert(id, face).is_some() {
                return Err(invalid());
            }
        }
        for _ in 0..edges {
            let key = [ComponentId(reader.u64()?), ComponentId(reader.u64()?)];
            let [marks] = reader.take::<1>()?;
            let edge = EdgeAttributes {
                sharp: marks & 1 != 0,
                seam: marks & 2 != 0,
                crease: part(f64::from_bits(reader.u64()?))?,
                bevel: part(f64::from_bits(reader.u64()?))?,
            };
            if marks > 3 || key != edge_key(key) || out.edges.insert(key, edge).is_some() {
                return Err(invalid());
            }
        }
        reader.0.is_empty().then_some(out).ok_or_else(invalid)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use super::*;

    #[test]
    fn byte_form_round_trips_and_damage_never_panics() {
        let mut attributes = Attributes::default();
        attributes.set_face(
            ComponentId(3),
            FaceAttributes {
                material: Some(ObjectId::from_u128(9)),
                shading: Shading::Smooth,
                uv: vec![(ComponentId(1), [0.0, 0.5]), (ComponentId(2), [1.0, 0.25])],
            },
        );
        attributes.set_edge(
            [ComponentId(2), ComponentId(1)],
            EdgeAttributes {
                sharp: true,
                crease: 0.5,
                ..EdgeAttributes::default()
            },
        );
        let bytes = attributes.encode();
        let read = |bytes: &[u8]| Attributes::decode(bytes, &Limits::STRICT);
        assert_eq!(read(&bytes).unwrap(), attributes);
        for end in 0..bytes.len() {
            assert!(read(&bytes[..end]).is_err());
        }
        for at in 0..bytes.len() {
            let mut damaged = bytes.clone();
            damaged[at] ^= 0xff;
            drop(read(&damaged));
        }
    }
}
