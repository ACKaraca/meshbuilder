# Open questions

Behaviors that need verification and design decisions not yet settled. Each entry names the
capabilities it affects and what closes it.

| ID | Question | Capabilities affected | Closed by |
|---|---|---|---|
| OQ-01 | Should the native up axis be Z (consistent with the other Arc products) or Y (common in character and game pipelines), given that interchange converts either way? The current decision is Z-up. | MB-IO-001, MB-SCENE-002, MB-PROJ-012 | Pipeline trials with glTF, USD and FBX round trips; confirm no rig or animation data degrades through axis conversion. |
| OQ-02 | Which scheme generates component identifiers for new elements so that results are deterministic and compact, and what is the memory cost on meshes of ten million faces? | MB-MOD-006, MB-SCENE-024, MB-ATTR-019 | Prototype in `meshbuilder-model` with measured memory and evaluation overhead against the budget in [ADR-0002](../adr/0002-stable-component-identity.md): measurement and draft recommendation below. |
| OQ-03 | How far does UDIM editing extend: tile-aware unfold and pack across hundreds of tiles, and tile-aware painting performance? | MB-UV-017, MB-UV-023, MB-UV-024 | Test corpus with 100+ tile assets; agreed limits written into the behavior cells. |
| OQ-04 | Which texel-density workflow is expected by users: per-shell matching only, or also per-object target tables enforced at export? | MB-UV-022, MB-IO-006 | User interviews with game-asset artists; decision recorded in the UV area. |
| OQ-05 | Which parts of the OpenPBR parameter set can the real-time viewport reproduce, and which must be listed as approximations? | MB-LOOK-001, MB-LOOK-026, MB-RENDER-001 | Image comparison between viewport and RenderBuilder over a reference material set. |
| OQ-06 | Are Open Shading Language nodes supported by RenderBuilder on the GPU path, and what viewport fallback is acceptable? | MB-LOOK-009 | RenderBuilder decision on shading-language support. |
| OQ-07 | Which OpenColorIO configuration ships as default, and how are configurations older than the current major version handled? | MB-PROJ-001, MB-PROJ-007 | Color-management review against the suite color policy. |
| OQ-08 | How much USD authoring depth is needed in phase 4: are inherits, specializes and opinion-strength editing required for first production use? | MB-USD-013, MB-USD-018 | Feedback from the W06 acceptance run with a pipeline partner. |
| OQ-09 | How should native constructs that USD cannot express (modifier stacks, geometry graphs, rigs) be preserved on USD export: custom schemas, a sidecar `.meshb` reference, or baked results only? | MB-IO-012, MB-USD-012, MB-USD-020 | Decision in [scene-and-usd.md](../architecture/scene-and-usd.md) after a prototype of each option. |
| OQ-10 | Is out-of-process Python fast enough for interactive tools that query evaluated geometry every frame, or is a shared-memory transport needed? | MB-SCRIPT-006, MB-SCRIPT-009 | Benchmark of the automation protocol with large geometry payloads; reopens the no-embedding decision if missed. |
| OQ-11 | Can WebAssembly plug-in nodes meet the evaluation budget of built-in nodes, and how is determinism enforced for floating-point code? | MB-GRAPH-031, MB-MOD-040, MB-SCRIPT-014 | Prototype of a plug-in modifier with timing and cross-machine hash comparison. |
| OQ-12 | What editing is possible on Gaussian-splat point data beyond display, placement, cropping and render hand-off? | MB-SCENE-006, MB-IO-022 | Review of the splat ecosystem and RenderBuilder support. |
| OQ-13 | What is the protocol and update granularity for live sessions with other running Arc products? | MB-ASSET-014 | Arc Scene contract extension agreed with ArchBuilder and SolidBuilder. |
| OQ-14 | Retopology, viewport preview capture and timeline settings are specified both in this set and in the reserved areas (MB-TOPO-013 and MB-TOPO-017 versus MB-SCULPT-043 and MB-SCULPT-044; MB-RENDER-005 versus MB-ANIM-046; MB-PROJ-010 versus the timeline object in ANIM). Which rows own each behavior? | MB-TOPO-013, MB-TOPO-017, MB-RENDER-005, MB-PROJ-010 | Review of both sets; the non-owning rows are rewritten as references or withdrawn. |
| OQ-15 | Which mesh-boolean robustness level is achievable natively for open, self-intersecting and coplanar inputs without a voxel fallback? | MB-TOPO-001, MB-TOPO-004, MB-TOPO-005 | Boolean regression corpus with pass criteria. |
| OQ-16 | How large can the frame cache be by default, and should it spill to disk? | MB-SCENE-038 | Memory measurements on reference character and effects scenes. |
| OQ-17 | Is the tick resolution for time (705,600,000 per second) sufficient for sub-frame simulation sampling at high frame rates without drift? | MB-PROJ-010, MB-SCENE-038 | Analysis in [evaluation.md](../architecture/evaluation.md) with simulation substep tests. |
| OQ-18 | Which open FBX reader passes the round-trip corpus under the dependency policy, and which takes and constraints must stay preserved foreign data? | MB-IO-010 | License review and corpus run per [ADR-0004](../adr/0004-fbx-through-isolated-bridge.md). |
| OQ-19 | What change granularity do host public APIs report, and when does polling by revision replace notifications in live link sessions? | MB-CONNECT-016, MB-CONNECT-018 | Connector prototypes per host recorded in `arc-connectors`; limits written into the behavior cells. |
| OQ-20 | Which delegate material forms and pass types can be supported uniformly, and what latency does shared-memory image return reach? | MB-RENDER-026, MB-RENDER-027, MB-RENDER-029 | Conformance scenes through several delegates; measurements recorded in [ADR-0007](../adr/0007-third-party-renderers-as-out-of-process-delegates.md). |
| OQ-21 | Which movie codecs are available on every platform through platform libraries for sequence render and clip decoding? | MB-COMP-002, MB-COMP-014 | Codec matrix per operating system. |
| OQ-22 | What task-success threshold must each assistance capability meet before the panel offers it, and which license terms must a generation endpoint state before a generated mesh may be kept in a document? | MB-ASSIST-001 to MB-ASSIST-016 | Thresholds recorded with the assistance task suite after its first live runs; a provenance and license policy for generated content |

## Draft answers

Decisions investigated in the repository and drafted for the maintainer's ruling. A draft answer
records evidence and a recommendation; it closes the question only when the ruling says so.

### OQ-02 — Component identifier scheme

Status: draft, 2026-11-30. The ruling is the maintainer's.

**Rule.** An operation that creates components derives each identifier from the node identifier of
the operation, the identifiers of the input components and an ordinal that separates one-to-many
cases. Ordered and unordered inputs are separated in the rule, because a face created from vertices
in winding order is not the same result as a set merged into one component. Components that pass
through an operation unchanged keep their identifier instead of deriving a new one. A caller-supplied
occupancy check resolves a collision deterministically and reports exhaustion instead of looping.
Prototype: `crates/meshbuilder-model/src/identity.rs`, with the determinism tests beside it.

**Measurement.** `cargo bench -p meshbuilder-model --bench identity`, one run on 2026-11-30 over one
million faces of a closed quad half-edge mesh in single precision: 1,000,000 vertices, 2,000,000
edges, 4,000,000 half-edges, 4,000,000 components. Sizes are the exact allocations of the vectors
that hold each structure, and every structure grows linearly with the face count, so the shares hold
at any size.

| Layout | Bytes | Share of mesh | Against the 15 percent budget |
|---|---|---|---|
| Baseline mesh: positions, half-edge records, face records | 84,000,000 | 100 % | — |
| One 64-bit identifier per vertex, edge and face | 32,000,000 | 38.1 % | over by 19,400,000 |
| Identifiers only for referenced components, 1 percent of them | 480,000 | 0.6 % | within |

Deriving all 4,000,000 identifiers took 184 ms in the same run, 46 ns per identifier. Projected to
ten million faces: baseline 840,000,000 bytes, dense identifiers 320,000,000 bytes (38.1 percent),
referenced identifiers 4,800,000 bytes (0.6 percent), budget 126,000,000 bytes.

**Finding.** Storing one 64-bit identifier for every component costs 38.1 percent of a mesh of
positions and topology, two and a half times the budget in ADR-0002. Adding per-vertex normals and
per-corner texture coordinates to the same mesh raises the baseline to 128,000,000 bytes and lowers
the share to 25.0 percent, still above the budget. The budget is reachable only when identifiers are
stored for the components that a document actually names.

**Draft recommendation.**

1. Keep the derivation rule as prototyped: deterministic, allocation-free, independent of thread
   count, platform and byte order, guarded by pinned values in the tests.
2. Do not store an identifier per component. Store a table from component slot to identifier for the
   components named by selection sets, recorded edits, overrides and attribute copies, and derive the
   identifiers of the remaining components into one evaluation buffer that is reused per object.
3. Count the derivation buffer against the evaluation scratch budget rather than the stored mesh, and
   rebuild the named table only for a revision that changed topology.
4. Derive once per evaluation and cache by revision: a full derivation of forty million components on
   ten million faces costs about 1.8 seconds single-threaded at the measured rate, which is too much
   to repeat per query.

**Open points for the ruling.**

- Does the budget in ADR-0002 describe a mesh of positions and topology, or a mesh that carries the
  attributes a modeled asset has? The measured share changes with the answer while the verdict does
  not: dense identifiers stay above 15 percent.
- Is a named-component table acceptable to the maintainer, given that resolution after a re-evaluation
  then costs a lookup plus the derivation buffer rather than a fixed array read?
- Should the measurement become a CI job? ADR-0002 asks for measurement in CI, and the benchmark is
  ready for it, but benchmark runs stay a maintainer decision for now.
- An identifier collision is possible in principle at 64 bits: a document with forty million
  components reaches a collision probability near 4e-5. The derivation resolves a collision through
  its occupancy check, but no test exercises it against real geometry yet.

Capabilities affected: MB-MOD-006, MB-SCENE-024, MB-ATTR-019.
