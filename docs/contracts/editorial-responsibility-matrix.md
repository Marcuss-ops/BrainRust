# Editorial decision ownership — responsibility × crate

- **Ticket:** [BR-RES-05](../tickets/residuals-2026-11-29/05-FEATURE-ENVY-OWNERSHIP.md)
- **Date:** 2026-11-29
- **Rule:** one owner per decision. A consumer may only *project* a value it
  does not own; it never invents a second policy for the same concept.

| Decision | Owner | Projection / consumer | Declared by |
| --- | --- | --- | --- |
| Semantic identity (`entity_id`, canonical surface, caption text) | `semantic-core` + `visualner` | `overlay-compiler` reads it; `RenderingGen` never resolves identity | `editorial_plan.v2` request |
| Motion selection (`motion_id`) | `overlay-compiler` planner, from the certified catalog | `RenderingGen` renders the id and rejects an unknown id | `motion_capabilities.v1` (`contracts/editorial-composition-v1`) |
| Typography default (font family, size) | `RenderingGen` owns the registry and aliases; the planner only fills an empty value | Planner emits a *requested* family; the renderer resolves it | `contracts/overlay-v2` plan fields |
| Caption layout (`below`, `beside`, …) | `overlay-compiler` planner | `RenderingGen` renders the layout | `editorial_plan.v2` item |
| Entity style (`entity_style_id`) | `RenderingGen` owns the `premiumEntityStyles` registry and aliases | The planner *requests* a style; it never redefines the catalog | `contracts/overlay-v2` + `editorial_plan.v2` |
| Palette / badge colour | `RenderingGen` style registry | Planner may pass an authored colour through | `contracts/overlay-v2` item style |
| Timing (`start_us`, `duration_us`) | `overlay-compiler` planner | `RenderingGen` honors the sealed window | `editorial_plan.v2` item |
| Attachment (dates, roles, relations) | `overlay-compiler` planner | `RenderingGen` lowers the attachment into layers | `contracts/editorial-composition-v1` |
| Chart and map lowering | `overlay-compiler` emits the semantic shape | `RenderingGen` lowers it to layers | `contracts/overlay-v2` corpus |

## Precedence inside a lane

A lane fills gaps; it does not overwrite authored intent. The order is:

1. **Item value** — set by the producer or an earlier pass.
2. **Canvas pin** — `canvas.entity_style_id` (and the analogous canvas pins).
3. **Lane default** — e.g. `premium_below_random_v1`, Playfair for a caption.

The entity-card defaulting in `planner/media.rs` and
`planner/presentation.rs` implements exactly this order. Before BR-RES-05 the
captioned branch skipped step 1, so every captioned card looked identical.
Before BR-NEW-03 the uncaptioned branch applied the canvas pin over an
authored item style, so the same violation existed in the other direction.
Both branches now fill only empty values, and each has its own test.

## The two acronym policies

`visualner/src/extractor/location.rs::is_acronym` and
`semantic-core/src/entity_linker.rs::is_acronym` stay separate on purpose:

| Policy | Bound | Why |
| --- | --- | --- |
| Location extractor | 2..=5 letters | A place label longer than five uppercase letters is a sentence fragment, not a place code. |
| Entity linker | ≥2 letters, no upper bound | `UNESCO` is a real identity surface and must link. |

Each module documents the difference and each has a test that pins its own
side (`location.rs` rejects `UNESCO`, `entity_linker.rs` accepts it). A single
shared function would force one of the two to be wrong.
