# Messages of the export of meshbuilder-io. Identifiers are registered in
# crates/meshbuilder-io/src/lib.rs.

mb-io-format-unknown = The file name must end in .obj, .stl, .ply or .glb.
mb-io-nothing-to-export = No object with a mesh was found to export.
mb-io-faces-triangulated = { $count } faces of { $name } were split into triangles.
mb-io-hierarchy-flattened = { $name } was written at its place in the scene, without its parent.
mb-io-parameters-dropped = The shape parameters of { $name } were not written, only its faces.
mb-io-export-mesh = Export mesh
mb-io-export-mesh-description = Writes objects of the scene to an OBJ, STL, PLY or GLB file and reports what the format cannot hold.
mb-io-import-format-unknown = The file name must end in .obj, .stl, .ply, .gltf or .glb.
mb-io-nothing-to-import = The file has no faces to import.
mb-io-unit-invalid = The unit of the file must be a length above zero.
mb-io-triangles-joined = { $count } pairs of triangles of { $name } were joined into four-sided faces.
mb-io-faces-skipped = { $count } faces of { $name } without an area or given twice were left out.
mb-io-attributes-dropped = { $name } lost { $count } things that cannot be kept, such as colors at the vertices or textures.
mb-io-import-mesh = Import mesh
mb-io-import-mesh-description = Creates objects from an OBJ, STL, PLY or glTF file and reports what was changed or left out.
mb-io-attributes-not-written = The materials and texture coordinates of { $name } cannot be held by this format.
mb-io-modifier-skipped = { $count } modifiers of { $name } could not be used and were left out.
mb-io-animation-not-written = The file has no place for { $count } animated values of { $name }.
