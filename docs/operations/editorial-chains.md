# Editorial chains (planner contract)

The Rust planner owns chain decisions; PipelineGen verifies and materialises
the bytes; RenderingGen lowers the chain into layers. This note records the
wire contract the planner emits for sequential overlays, the automatic
mixed-family transition and the explicit cumulative opt-in.

## Default chain

`coalesce_chained_overlays` fuses nearby, same-scene overlays after
admission. A motion must be declared in `motion_capabilities`; the catalog is
the only admission authority (ED-08), including for items whose motion comes
from an editorial bullet pin.

- Text and card families chain when their motion declares both
  `supports_chain` and `supports_shared_canvas`.
- A captioned entity image and its pending entity card share one chain; plain
  photos stay standalone so a slideshow cannot interrupt a text card. The one
  exception is a photo next to a different overlay family: it joins that run as
  the image the next overlay is composed over.
- A run whose adjacent segments belong to different families (image, text,
  card) is fused with the **settled-backdrop composition** even without the
  explicit cumulative knob: each segment keeps its authored window, and the
  previous segment becomes a blurred 12 px PNG backdrop behind the next one.
  An entity card and the verified portrait Go promotes it into share one
  `entity_id`, so they are one editorial object and keep the sequential
  handoff. Authored windows routinely overlap (a phrase starts while the date
  is still on screen); the transition needs the next segment to start at least
  500 ms after the previous one, so its entrance has settled. The previous
  segment's tail past the next start is not rendered by the composition and is
  trimmed from the plan, which also guarantees the captured prefix cannot
  contain the incoming overlay.
- The image that introduces a different overlay is a **hero**: a plain photo
  (no caption, no image layers) fills a deterministic 75..100% of the frame with
  `cover`, centred. The percentage is sampled from the plan/video/item identity,
  so a replay renders the same crop. Its authorial `image_backdrop` is dropped:
  the hero plays over the live video and only the settled snapshot becomes the
  blurred backdrop.
- `TIMELINE_DATE_CARD` is a card: nearby dates fuse into a `mixed_chain` with
  the same preferred 2.5 s hold and 400 ms handoff as captioned entity cards.
  The date is still folded onto an entity card first when its sentence names
  one, so an attached date never chains twice.
- Maps, charts, sound effects, grouped motions and layered images never chain.
- `chain_disabled > 0` wins over every other knob. `chain_enabled` or
  `chain_gap_ms` enables the pass; `chain_gap_ms` is capped at 5s,
  `chain_max_segments` at 10 (never below 2), and `chain_handoff_ms` is
  capped at 2s (0 abuts the segments).
- Same-family runs are laid out sequentially: the first keeps the group start,
  later segments start after the handoff, and a chain that spills past the
  scene end is trimmed to the segments that fit. The tail stays standalone.
  Mixed-family runs keep their authored windows instead (settled backdrop).

Emitted keys: `chain_count`, `chain_camera`, `chain_gap_us` and
`chain_segments[]` (`start_us`, `duration_us`, `text`, `group_id`,
`subgroup_id`, `motion_id`, `preset_id`, `image_preset_id`, `template_id`,
`kind`, `entity_id`, caption fields, `motion_params`, `asset_id`/`assets`).

## Cumulative opt-in

`animation_counts.chain_mode_cumulative > 0` is an explicit opt-in on top of
the default chain pass. It exists for a sequence whose source windows are
already authored: a photo, a timeline date and a caption can coexist because
each keeps its own canvas, timing and motion. Mixed-family runs take the same
composition automatically (see the default chain rules above); the knob still
applies it to same-family runs too.

- The same-scene, gap, segment-count and admission rules still apply.
  `chain_disabled` still wins. The automatic mixed-family pass additionally
  needs the 500 ms lead described above; the explicit opt-in composes any
  authored windows as written.
- The catalog is still the admission authority, but cumulative segments do
  not need `supports_chain`/`supports_shared_canvas`: they keep independent
  canvases and authored timings instead of the shared choreography.
- Plain photos and `TIMELINE_DATE_CARD` items may join the chain (dates also
  chain in sequential mode, with the card hold and handoff).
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
| `chain_preserve_timing` | `true` | Use `chain_segments[].start_us`/`duration_us` as written; an automatic mixed-family transition trims the previous tail at the next start. |
| `chain_preserve_motion` | `true` | Use each segment's own motion; do not apply one chain motion. |

## Consumer requirement

A renderer that ignores `chain_mode` would apply the default handoff to
authored windows, which is a different edit. The keys are additive and old
consumers ignore them safely, but cumulative output is only certified once
RenderingGen honours `chain_mode`, `chain_background`,
`chain_preserve_timing` and `chain_preserve_motion`.

RenderingGen owns the visual lowering of this contract:

- a plain image segment followed by a non-image segment (`cumulative` PNG
  chains only) takes the hero geometry — 75..100% of the canvas, `cover`,
  centred, sampled from `plan_id`/`video_id`/item identity;
- the installed settled snapshot is scaled to `0.96` so the previous overlay
  recedes slightly as it becomes the backdrop;
- captioned cards, composites and image runs keep their authored card
  geometry.
