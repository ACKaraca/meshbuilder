# Architecture overview

How MeshBuilder is built on `arc-core`: the crates of this repository, the runtime flows, the
product-specific subsystems, threading, performance targets, the automation surface and the testing
strategy. Suite-wide decisions are in the
[suite ADRs](https://github.com/ACKaraca/arc-suite/tree/main/docs/adr).

## Crates

| Crate | Layer | Responsibility |
|---|---|---|
| `meshbuilder-model` | headless, L3-level | Domain objects ([domain model](domain-model.md)), component identity, the geometry operation library used by commands, modifiers and graph nodes, evaluation node types, attribute rules |
| `meshbuilder-commands` | headless | User-level commands on the model with parameter schemas; prompt machines for interactive tools |
| `meshbuilder-io` | headless | Mapping between the domain model and interchange formats; USD stage hosting and native edit mapping ([scene and USD](scene-and-usd.md)) |
| `meshbuilder-ui` | UI | Tools, editors (outliner, graph editor, UV editor, layer stack editor, render view), manipulators, viewport interaction |
| `apps/meshbuilder` | app | Desktop application wiring |
| `apps/meshbuilder-cli` | app | Headless CLI: convert, validate, evaluate graphs, capture, run commands, serve the automation protocol |

New crates are added only for a real second boundary. Expected triggers: a `meshbuilder-sim` crate
when the first solver lands (solvers have their own numerical test suites and release cadence), and
a device-input crate when live motion-capture devices need platform-specific code. The render
delegate host ([ADR-0007](../adr/0007-third-party-renderers-as-out-of-process-delegates.md)) and any
licensed conversion bridge ([ADR-0004](../adr/0004-fbx-through-isolated-bridge.md)) are separate
executables outside the main build. Connectors live in the separate `arc-connectors` repository and
exchange the Arc exchange package; they are not part of this workspace.

```mermaid
graph TD
  app[apps/meshbuilder] --> ui[meshbuilder-ui]
  cli[apps/meshbuilder-cli] --> cmd
  ui --> cmd[meshbuilder-commands]
  ui --> io
  cmd --> model[meshbuilder-model]
  cli --> io[meshbuilder-io]
  io --> model
  subgraph core["arc-core"]
    L6[arc-app, arc-ui]
    L5[arc-gpu]
    L4[arc-nodes, arc-scene, arc-io-usd, arc-io-mesh]
    L3[arc-doc, arc-command]
    L1[arc-geom, arc-mesh]
    L0[arc-base]
  end
  ui --> L6
  ui --> L5
  io --> L4
  model --> L4
  model --> L3
  model --> L1
  model --> L0
```

## Implemented so far

- **Objects.** A scene object (`meshbuilder.object`) has a name, a position, three angles applied
  about X, Y and Z in this order, three scale factors and a parent, which is its owner in the
  document. It refers to a mesh (`meshbuilder.mesh`), which several objects can share. Deleting the
  last object of a mesh deletes the mesh.
- **Mesh.** A mesh is a box, plane, cylinder or sphere with its parameters, or an edited polygon
  mesh. Vertices and faces carry 64-bit identifiers. Those of a primitive derive from the mesh and
  the place of the component, so another size keeps them; the first edit of a primitive drops the
  parameters and keeps the identifiers. An operation derives the identifiers of new components from
  the operation and the components they come from, and leaves those it does not touch alone.
- **Commands.** `meshbuilder.primitive.create`; `meshbuilder.object.instance`, `duplicate`,
  `move`, `transform`, `parent`, `set_field` and `delete`; `meshbuilder.mesh.extrude_faces`,
  `inset_faces`, `subdivide`, `insert_loop`, `merge`, `move`, `delete` and the query `faces`;
  `meshbuilder.file.import_mesh` and `export_mesh`. A number without a unit is in meters or radians.
- **Export.** OBJ and STL hold triangles; faces with more corners are triangulated, and the loss
  report counts them.
- **Import.** OBJ, STL, PLY and glTF files become one object for each mesh of the file, placed as in
  the file. Corners at the same place are welded, and two triangles in one plane that form a convex
  four-sided face are joined, unless `join_triangles` is off. `unit` is the length of one unit of the
  file in meters and `up` its vertical axis, which is Y for glTF and Z otherwise. Materials, normals
  and texture coordinates are not read; the loss report counts what was left out.
- **Applications.** `meshbuilder-cli` runs the shared subcommands of the suite. `meshbuilder` shows
  the scene shaded with its edges, the scene list, the property grid and the command line.
- **Picking.** The options strip and the keys `1` to `4` choose what a click in the viewport picks:
  objects, vertices, edges or faces. A click replaces what is picked, Shift adds to it, and Ctrl
  (Command on macOS) toggles. Only components that no face hides are picked, and all of them belong
  to one object. They are kept by identifier, an edge by those of its two vertices, so what an edit
  leaves in place stays picked. A mesh command that names neither an object nor components acts on the
  picked ones, and refuses to run in a component mode without them; Delete then deletes
  components, not the object. A rectangle dragged to the right picks the components inside it, one
  dragged to the left also those it touches. Escape drops the picked components first and the
  selected object second.
- **Moving.** Handles stand in the middle of the picked components or, in object mode, of the
  selected objects: an arrow along each axis of the scene and a dot that moves in the plane of the
  view. A drag shows the edges at the moving vertices and the distance; its release runs one
  `meshbuilder.mesh.move` or `meshbuilder.object.move`, and Escape drops it. The command typed
  without components moves the picked ones.
- **Files in the window.** An import or export may use the folder of the file that was typed or
  chosen in the dialog, and no other. A relative path starts at the folder of the document.

Edited geometry is one value of the mesh object. The chunked assets of
[ADR-0006](../adr/0006-dense-geometry-as-chunked-assets.md), modifiers, snapping of a
drag and handles that rotate or scale are not implemented.

## Use of `arc-core`

| Crate | Used for |
|---|---|
| `arc-base` | Identifiers, units and quantities (metres, radians), tolerances, colors, errors |
| `arc-geom` | Curves, NURBS curves and surfaces, intersections, planar regions for curve booleans and fills, spatial indexes |
| `arc-mesh` | Half-edge polygon mesh, attributes, subdivision surfaces, mesh booleans, simplification |
| `arc-solve` | Expression engine for driven parameters and the graph expression node |
| `arc-doc` | Document store, transactions, operation journal, dependency graph and regeneration scheduler, external references, package storage and assets |
| `arc-command` | Command registry, parameter schemas, prompt machines, macro recording, automation protocol endpoint, headless runner |
| `arc-nodes` | Typed dataflow engine for geometry graphs, modifier stacks, material graphs, rigs and simulation zones |
| `arc-scene` | Arc Scene description and streaming to RenderBuilder; OpenPBR material model |
| `arc-io-usd`, `arc-io-mesh`, `arc-io-step`, `arc-io-dxf`, `arc-io-dwg`, `arc-io-ifc`, `arc-io-pointcloud` | Neutral format models; MeshBuilder owns the mapping in `meshbuilder-io` |
| `arc-hub-api` | File versioning, production tracking context, render queue submission, multi-user change sets |
| `arc-gpu` | Viewport rendering, picking, GPU subdivision and instancing, overlays |
| `arc-ui`, `arc-app` | Docking workspace, viewport widget, node editor, property grid, outliner, theming, settings, localization, plug-in loading, assistant panel |

Alembic, OpenVDB, MaterialX documents, OpenColorIO, OpenSubdiv-compatible evaluation and Ptex are
consumed through format and library crates that meet the dependency policy; where a needed library
is not on the license allowlist it is isolated per ADR-0009.

## Runtime flows

```mermaid
sequenceDiagram
  participant U as UI / script / CLI
  participant C as arc-command
  participant D as arc-doc transaction
  participant G as evaluation graph
  participant V as viewport, render stream, exporters
  U->>C: command with parameters
  C->>D: validate, open transaction, apply operations
  D->>D: journal entry (undo, recovery, change set)
  D->>G: mark dirty nodes from changed objects
  G->>G: parallel evaluation (revision-tagged)
  G->>V: evaluated geometry, transforms, materials
  V->>V: GPU upload, Arc Scene delta, cache update
```

1. **Command to transaction.** Every change, from a manipulator drag to a script call, is a command
   that validates parameters and applies element-level operations in one transaction. A fault inside
   a command rolls the transaction back.
2. **Transaction to evaluation.** The transaction reports changed objects and properties; the
   evaluation graph marks dependent nodes dirty and schedules them ([evaluation](evaluation.md)).
3. **Evaluation to views.** Evaluated results carry the document revision; the viewport, the Arc
   Scene stream to RenderBuilder, the frame cache and open editors consume only results matching the
   current revision.
4. **Interactive tools.** A tool runs a prompt machine that previews results by evaluating the
   command on a scratch branch of the evaluation graph and commits one transaction at the end.

## Product-specific subsystems

| Subsystem | Location | Notes |
|---|---|---|
| Geometry operation library | `meshbuilder-model` | One implementation per operation, called by commands, modifier nodes and graph nodes |
| Component identity | `meshbuilder-model` | Identifier generation and propagation rules ([ADR-0002](../adr/0002-stable-component-identity.md)) |
| Modifier stack view | `meshbuilder-model`, `meshbuilder-ui` | Linear projection of an object's geometry graph ([ADR-0001](../adr/0001-modifier-stack-as-graph-view.md)) |
| Frame cache | `meshbuilder-model` on `arc-doc` | Per-frame evaluated results with memory budget ([ADR-0005](../adr/0005-time-as-evaluation-input-and-frame-cache.md)) |
| Dense data storage | `meshbuilder-model` on `arc-doc` assets | Chunked content-addressed geometry and sculpt layers ([ADR-0006](../adr/0006-dense-geometry-as-chunked-assets.md)) |
| USD stage host | `meshbuilder-io` | Stage objects, layer editing, native edit mapping ([scene and USD](scene-and-usd.md)) |
| Render integration | `meshbuilder-io` on `arc-scene` | Arc Scene export and incremental streaming to RenderBuilder |
| Render delegate hosting | `meshbuilder-io`, separate host executable | USD stage feed, IPC and shared-memory image return, watchdog ([ADR-0007](../adr/0007-third-party-renderers-as-out-of-process-delegates.md)) |
| Connector exchange | `meshbuilder-io` | Exchange package mapping, connector links, round-trip merge, live link sessions (MB-CONNECT-001 to MB-CONNECT-022) |
| Sequencer and compositor | `meshbuilder-model` on `arc-nodes` and `arc-doc` | Edit sequences, compositing graphs with tiled float evaluation and a per-frame cache; media decoding through platform libraries |
| Drawing animation | `meshbuilder-model` | Stroke frames stored as chunked assets, stroke modifiers as graph nodes |
| Retopology and UV solvers | `meshbuilder-model` | Unfold, pack, quad remesh; numerical code with dedicated tests |

## Threading and background work

- The UI thread handles input, layout and drawing only; it never evaluates geometry.
- Evaluation runs on a work-stealing thread pool sized to the machine; independent nodes run in
  parallel and data-parallel nodes split work internally.
- Long tasks (imports, exports, bakes, cache fill, thumbnail rendering, library indexing) run as
  cancellable background jobs with progress reporting; their results are applied as transactions or
  attached as revision-tagged derived data.
- GPU work (subdivision display, instancing, picking) is submitted by the viewport from evaluated
  data; no model state lives only on the GPU.
- RenderBuilder, render delegate hosts and licensed bridges are separate processes; their failure
  never affects the document.

## Performance targets

| Target | Value | Rationale |
|---|---|---|
| Viewport frame rate while navigating | 60 frames per second for 10 million displayed triangles on a mid-range GPU | Interactive navigation is the most frequent action |
| Modeling command latency | Under 50 ms from release to updated display for a 100,000-face mesh | Perceived as immediate |
| Modifier parameter drag | Updated result at 30 frames per second for a 5-modifier stack on a 100,000-face mesh | Parameter tuning is done by dragging |
| Playback from frame cache | Scene frame rate for any scene whose cache fits the budget | Animation review needs real time |
| Document open to first view | Under 3 s for a 2 GB document | Partial loading of dense assets defers bulk data |
| Outliner | Under 16 ms per frame with one million objects | Virtualized tree |
| Parallel scaling | At least 70 percent efficiency at 16 cores on a scene of 100 independent deforming objects | Evaluation must use the machine |

Targets are verified by benchmark scenes in CI; regressions beyond 10 percent fail the benchmark job.

## Automation surface

- **Commands**: every action is a registered command ([17-scripting-and-extensibility](../product/capabilities/17-scripting-and-extensibility.md)).
- **Arc Automation Protocol**: JSON-RPC over stdio or a local socket; document queries, command
  execution, event subscriptions, evaluated-geometry queries.
- **CLI**: `meshbuilder-cli` for conversion, validation, graph evaluation, capture and protocol
  serving.
- **Node graphs**: geometry, material, rig and simulation graphs on `arc-nodes`.
- **Plug-ins**: sandboxed WebAssembly modules contributing commands, modifiers, nodes, importers,
  exporters and manipulators.
- **Model Context Protocol endpoint**: derived from the registry for assistants.

## Testing strategy

| Test kind | Scope |
|---|---|
| Operation tests | Each geometry operation on reference meshes: topology counts, attribute propagation, component identity preservation, tolerance-bounded positions |
| Property tests | Randomized meshes through operation sequences: validity invariants, no panics, determinism |
| Golden hashes | Evaluated geometry hashes of reference documents per frame, compared across thread counts and platforms |
| Interchange round trips | Export and re-import through independent readers (glTF validator, USD reader, Alembic reader) with loss-report checks |
| Connector exchange | Recorded exchange packages per host application, round-trip identity and merge scenarios, live link recovery on lost connections |
| Delegate conformance | Reference scenes through each supported render delegate, crash and hang injection |
| Fuzzing | Every importer, the document loader and the automation protocol parser |
| Viewport image tests | Reference renders of display modes and overlays compared with tolerance |
| Workflow tests | The [reference workflows](../product/workflows.md) scripted through the automation protocol, headless |
| Benchmarks | The performance targets above |
