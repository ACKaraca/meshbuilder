# Documentation map

Every document in this repository, one line each.

| Document | Content |
|---|---|
| [product/vision.md](product/vision.md) | Purpose, users, principles, scope, non-goals, positioning, differentiators |
| [product/capabilities/README.md](product/capabilities/README.md) | Capability legend, area list with row counts, area boundaries |
| [product/capabilities/](product/capabilities/README.md) | One file per functional area, `MB-<AREA>-<NNN>` rows |
| [product/workflows.md](product/workflows.md) | Sixteen reference workflows with acceptance results |
| [product/open-questions.md](product/open-questions.md) | Unsettled behaviors and decisions (`OQ-nn`) |
| [architecture/overview.md](architecture/overview.md) | Crates, use of `arc-core`, runtime flows, threading, performance targets, automation, testing |
| [architecture/domain-model.md](architecture/domain-model.md) | Object types, relationships, invariants, identity, regeneration rules |
| [architecture/evaluation.md](architecture/evaluation.md) | Dependency-graph evaluation, dirty propagation, parallel scheduling, caching, time, determinism |
| [architecture/scene-and-usd.md](architecture/scene-and-usd.md) | Native scene model versus OpenUSD, MaterialX and OpenPBR interchange, Arc Scene contract |
| [architecture/interoperability.md](architecture/interoperability.md) | Formats by direction and fidelity, mapping, validation, loss reports |
| [engineering/manual-test-guide.md](engineering/manual-test-guide.md) | Trying the application by hand: a tour with expected results, the CLI, known limits |
| [roadmap.md](roadmap.md) | Milestones on suite phases with scope and exit criteria |
| [adr/README.md](adr/README.md) | Product decision records and template |
| [glossary.md](glossary.md) | MeshBuilder vocabulary |
