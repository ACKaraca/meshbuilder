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

Buttons are named as in the English interface and are on the tab given in brackets. A drag with the
middle mouse button moves the view, with Shift it turns it, and the wheel zooms; **Zoom Extents**
[Display] shows everything. A tool shows its result at once: move the mouse or type a value, then
click or press Enter; Escape drops it. Its settings stay in the Properties panel, where the last step
can still be changed.

| # | Do | Expect |
|---|---|---|
| 1 | **Box** [Create], then change its width in Properties | A box of 1 m stands selected in the viewport and follows the new width |
| 2 | Every other shape [Create] | Each appears selected with its own settings |
| 3 | Drag the red arrow; press `g`, `x`, type `1`, Enter; the same with `r` and `s` | The object moves, turns and scales along the axis |
| 4 | Press `4` and click the top face, then `i`, `0.2`, Enter, `e`, `0.5`, Enter | A smaller face appears inside and rises by half a meter |
| 5 | Press `3`, click an edge, then `b` | The edge becomes a slanted face that follows the mouse |
| 6 | **Loop cut**, **Knife** and **Slice with a plane** [Mesh] | A ring runs around the box; the drawn line cuts the faces |
| 7 | Double click an edge or a face | The edge loop or the connected part is picked |
| 8 | The tools of [Shape] on picked vertices | They are slid, relaxed, flattened, aligned or mirrored |
| 9 | Two overlapping objects, both selected, **Difference** [Edit] | The first one has the shape of the second cut out |
| 10 | **Subdivision surface**, **Mirror**, **Array** [Modifiers] | Each is added to the list in Properties and can be changed, switched off, moved, applied and removed |
| 11 | A sphere with 128 segments and 64 rings, **Draw** [Sculpt], drag over it | The surface rises under the circle; `a`/`s` change the radius, `q` ends |
| 12 | The plus in Materials, choose a color, pick faces, **Assign** | The faces have the color |
| 13 | `k`, another frame in the Timeline, move the object, `k`, `p` | The object moves between the two keys; the keys can be dragged |
| 14 | **Camera from the view** [Scene], then **Save picture** | A PNG file shows what the camera sees, with shadows |
| 15 | **Unwrap** [UV] on a selected object, export as GLB | The file has UV coordinates |
| 16 | **Undo** until nothing changes, then **Redo** | Every step goes back and returns exactly |
| 17 | Export as OBJ, STL, PLY and GLB and import each | The objects appear upright and in place |
| 18 | Ctrl+S, close, start again and open the `.meshb` file | The scene is as it was; files of 0.1.0 open as well |

## Keys over the viewport

`1` to `4` objects, vertices, edges, faces; Tab changes between objects and faces. A right click opens
a menu with the tools of the mode.

| Objects | | Vertices, edges and faces | |
|---|---|---|---|
| `g` `r` `s` | move, rotate, scale | `g` `r` `s` | move, rotate, scale |
| `D` | duplicate | `e` `i` `b` | extrude, inset, bevel |
| `j` | join | `c` `k` | loop cut, knife |
| `h` `i` `u` | hide, isolate, show all | `f` `w` `j` | fill, bridge, connect |
| `k` `p` | key, play | `m` `t` `p` | merge, triangulate, separate |
| `x` | delete | `v` `u` `n` | slide, unwrap, make normals consistent |
| | | `a` `l` `.` `,` | all, linked, grow, shrink |
| | | `o` `D` `x` | soft falloff, duplicate faces, delete |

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

- Textures, lights placed in the scene, node graphs, rigging and simulation do not exist. Roughness
  and metalness are stored and exported but not shown.
- A picked open border alone is not beveled. A boolean needs closed bodies.
- The lathe modifier needs an open surface.
- Sculpting moves the vertices there are; it needs a dense mesh.
- A glTF file that keeps its data in separate files is not read; use `.glb`.
- Pictures are saved as PNG files, one for each frame; there is no video file.

Report a problem as an issue of this repository with the steps, the expected and the actual result,
and the version (`meshbuilder.exe --version`).
