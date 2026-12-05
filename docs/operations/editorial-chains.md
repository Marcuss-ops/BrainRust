# Editorial chains (planner contract)

The Rust planner owns chain decisions; PipelineGen verifies and materialises
the bytes. This note records the wire contract the planner emits for
sequential overlays and the explicit cumulative opt-in. It is a producer
contract: no renderer in this repository consumes `chain_mode` yet.

## Default chain

`coalesce_chained_overlays` fuses nearby, same-scene overlays after
admission. A motion must be declared in `motion_capabilities`; the catalog is
the only admission authority (ED-08), including for items whose motion comes
from an editorial bullet pin.

- Text and card families chain when their motion declares both
  `supports_chain` and `supports_shared_canvas`.
- A captioned entity image and its pending entity card share one chain; plain
  photos stay standalone so a slideshow cannot interrupt a text card.
- `TIMELINE_DATE_CARD` stays standalone: a date interrupts a sequence, it
  does not join one.
- Maps, charts, sound effects, grouped motions and layered images never chain.
- `chain_disabled > 0` wins over every other knob. `chain_enabled` or
  `chain_gap_ms` enables the pass; `chain_gap_ms` is capped at 5s,
  `chain_max_segments` at 10 (never below 2), and `chain_handoff_ms` is
  capped at 2s (0 abuts the segments).
- Segments are laid out sequentially: the first keeps the group start, later
  segments start after the handoff, and a chain that spills past the scene end
  is trimmed to the segments that fit. The tail stays standalone.

Emitted keys: `chain_count`, `chain_camera`, `chain_gap_us` and
`chain_segments[]` (`start_us`, `duration_us`, `text`, `group_id`,
`subgroup_id`, `motion_id`, `preset_id`, `image_preset_id`, `template_id`,
`kind`, `entity_id`, caption fields, `motion_params`, `asset_id`/`assets`).

## Cumulative opt-in

`animation_counts.chain_mode_cumulative > 0` is an explicit opt-in on top of
the default chain pass. It exists for a sequence whose source windows are
already authored: a photo, a timeline date and a caption can coexist because
each keeps its own canvas, timing and motion.

- The same-scene, gap, segment-count, admission and overlap rules still
  apply. `chain_disabled` still wins.
- The catalog is still the admission authority, but cumulative segments do
  not need `supports_chain`/`supports_shared_canvas`: they keep independent
  canvases and authored timings instead of the shared choreography.
- Plain photos and `TIMELINE_DATE_CARD` items may join the chain.
- Each segment keeps its source `start_us` and `duration_us`; no handoff is
  inserted, so `chain_gap_us` is `0`. The chain window is the union of its
  segments (first start to last end), and a group is only fused while its
  segments fit before the scene end; the fitting prefix is fused and the
  remainder stays standalone.
- No time or motion is synthesised. A cumulative chain reports where its
  segments came from through `group_id`, `subgroup_id` and `motion_id`.

Additional keys emitted only in this mode:

| Key | Value | Meaning |
| --- | --- | --- |
| `chain_mode` | `"cumulative"` | The renderer must use the explicit segment timings. |
| `chain_background` | `"previous_settled_png_blurred"` | Keep the last settled frame, blurred, instead of fading to the floor. |
| `chain_background_blur_px` | `12` | Blur radius applied to the settled backdrop. |
| `chain_cross_group` | `true` | Segments may come from different editorial groups. |
| `chain_preserve_timing` | `true` | Use `chain_segments[].start_us`/`duration_us` as written. |
| `chain_preserve_motion` | `true` | Use each segment's own motion; do not apply one chain motion. |

## Consumer requirement

A renderer that ignores `chain_mode` would apply the default handoff to
authored windows, which is a different edit. The keys are additive and old
consumers ignore them safely, but cumulative output is only certified once
RenderingGen honours `chain_mode`, `chain_background`,
`chain_preserve_timing` and `chain_preserve_motion`; that cross-repo change
is not part of this checkout.
