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
mb-model-uv-missing = Unwrap or project texture coordinates first.
mb-model-modifier-target = Choose the other object in the settings of the modifier.
mb-model-modifier-target-missing = The other object of the modifier is gone or has no mesh. Choose another one.
mb-model-modifier-cycle = The objects of the modifiers refer to each other in a circle or over more than { $max } steps.
mb-model-modifier-flat = The object has no size along this axis. Choose another axis.
mb-model-boolean-open = Both objects must be closed bodies without holes in their surface. Merge parts of one object that touch each other.
mb-model-boolean-failed = The two objects touch in a way that cannot be computed. Move one of them a little.
mb-model-profile-closed = Only an open surface with a border can be swept, such as a plane.
mb-model-profile-flat = The surface lies along the way of the sweep. Choose another axis or a height.
