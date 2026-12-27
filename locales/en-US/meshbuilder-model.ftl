# Messages of the errors of meshbuilder-model. Identifiers are registered in
# crates/meshbuilder-model/src/error.rs.

mb-model-mesh-invalid = The mesh is damaged: a face or a vertex breaks a rule of its structure.
mb-model-limit-exceeded = The mesh would hold more { $what } than allowed.
mb-model-ids-exhausted = No free identifier was found for a new vertex or face.
mb-model-component-id-invalid = This is not a vertex or face identifier.
mb-model-vertex-not-found = The mesh has no vertex { $vertex }.
mb-model-edge-not-found = The mesh has no edge { $edge }.
mb-model-mesh-empty = No face would be left. Delete the object instead.
mb-model-merge-too-few = Pick two or more vertices to merge.
mb-model-factor-invalid = The factor must lie between 0 and 1.
mb-model-loop-unavailable = A loop needs a face with four corners beside the edge.
mb-model-face-not-found = The mesh has no face { $face }.
mb-model-face-degenerate = The face { $face } has no area or no usable corner, so it cannot be edited.
mb-model-distance-invalid = The distance must be a number other than zero; an inset needs a positive one.
mb-model-inset-too-large = The inset is too large for the face { $face }.
mb-model-shape-fields = The sizes do not fit the shape; sizes are positive and at most 1,000,000 m.
mb-model-scale-zero = The scale factors must be numbers other than zero, at most 1,000,000.
mb-model-transform-out-of-range = The object would lie too far away or become too large.
mb-model-transform-sheared = The object would be skewed below this parent, which its position, rotation and scale cannot express.
mb-model-hierarchy-cycle = An object cannot be placed below itself.
mb-model-hierarchy-too-deep = The scene hierarchy can be at most { $max } levels deep.
mb-model-wrong-type = The command does not work on an object of this type.
mb-model-setting-range = The value of { $field } is outside its range.
mb-model-settings-invalid = The stored settings cannot be read.
mb-model-edge-shared = An edge with more than two faces, or with two faces that look in opposite directions, is in the way.
mb-model-bevel-border = Pick an edge that lies between two faces.
mb-model-bridge-loops = Pick two separate groups of faces without holes, or two separate rows of border edges.
mb-model-bridge-touches = The bridge would run along edges that already have two faces. Inset the picked faces first.
mb-model-no-hole = Pick an edge or a vertex on the border of a hole.
mb-model-fill-grid = A grid needs a hole with an even number of sides, at least four.
mb-model-slice-misses = The plane cuts none of the faces.
mb-model-knife-points = A cut needs two or more points, at most { $max }.
mb-model-knife-off-mesh = Point { $point } of the cut does not lie on the mesh.
mb-model-knife-blocked = From point { $point } the cut leaves its face or crosses itself. Add a point on each edge it passes.
