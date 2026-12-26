# Manual test guide

A tour of the application for a person with a mouse, with the result to expect at each step. What
exists is listed in the [architecture overview](../architecture/overview.md#implemented-so-far).

## Start

- **A packed build (Windows).** Unpack the zip and start `meshbuilder.exe`. The applications are not
  signed, so Windows warns at the first start.
- **From source.** `cargo run --release -p meshbuilder`. The pinned toolchain is installed by
  `rustup` on the first build.

Settings, recent files and logs are in `%APPDATA%\meshbuilder` on Windows,
`~/Library/Application Support/meshbuilder` on macOS and `~/.local/share/meshbuilder` on Linux. When
the application does not open, `logs/start.log` there says how far the start came; the one before is
`logs/start-previous.log`. Attach both to the issue.

## Tour

Buttons are named as in the English interface. A drag with the middle mouse button
moves the view, with Shift it turns it, and the wheel zooms; **Zoom Extents** shows everything.

| # | Do | Expect |
|---|---|---|
| 1 | Press **Box** | A box of 1 m stands in the viewport, selected, with three arrows and a dot in its middle, and is listed in the Scene panel |
| 2 | Drag the red arrow | The box moves along X and the distance is shown. Escape during a drag puts it back |
| 3 | Press `4` (faces) and click the top face | The face is highlighted and the handles move to it |
| 4 | Press **Inset**, type `0.2`, Enter | A smaller face appears inside the top face and is still picked |
| 5 | Press **Extrude**, type `0.5`, Enter | The picked face rises by half a meter. `-0.3` pushes it in |
| 6 | Press `2` (vertices), click a corner and drag an arrow | Only that corner moves |
| 7 | Drag a rectangle to the right over some corners, then one to the left | To the right picks what is inside, to the left also what is touched; hidden corners are left out |
| 8 | With two or more corners picked, press **Merge** | They become one corner in their middle |
| 9 | Press `3` (edges), click an edge of a box, press **Loop Cut** | A ring of new edges runs around the box through the middle of that edge |
| 10 | Press `4`, pick a face, press **Subdivide** | The face becomes four |
| 11 | Pick a face and press Delete | The face is gone and the mesh has a hole |
| 12 | Press `1` (objects), click the object, press **Duplicate** or Ctrl+D | A copy stands at the same place, selected; drag it away and edit it, and the first one stays as it was |
| 13 | Press **Undo** until nothing changes, then **Redo** | Every step goes back and returns exactly |
| 14 | Press **Export** and save as `test.obj`, then as `test.stl` | The command line shows the written file |
| 15 | Press **Import** and choose `test.obj` | The objects of the file appear with their faces and are selected |
| 16 | Import a glTF, GLB or PLY file of your own | Its meshes appear upright and in place, without materials |
| 17 | Save with Ctrl+S, close, start the application again and open the `.meshb` file | It starts as the first time and the scene is as it was |

Every button writes its command on the command line, where it can be typed as well, for example
`meshbuilder.primitive.create sphere radius=2`. An import in millimeters is
`meshbuilder.file.import_mesh path=part.stl unit=0.001`.

## Without the window

Folders and files are given as absolute paths:

```sh
meshbuilder-cli run /work/a.meshb --create --save --allow-edit --write-root /work --command meshbuilder.primitive.create --params '{"shape":"box"}'
meshbuilder-cli run /work/a.meshb --write-root /work --command meshbuilder.file.export_mesh --params '{"path":"/work/a.obj"}'
```

`meshbuilder-cli commands` lists every command with its parameters.

## Known limits

- Materials, textures, lights, modifiers, UV editing, rigging and animation do not exist yet.
- Export writes OBJ and STL with triangles; import joins the triangles again.
- A glTF file that keeps its data in separate files is not read; use `.glb`.
- Rotation and scale of an object are typed in the Properties panel; there are no handles for them.
- Edges on curved surfaces can look broken from some angles.

Report a problem as an issue of this repository with the steps, the expected and the actual result,
and the version (`meshbuilder.exe --version`).
