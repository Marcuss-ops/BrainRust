use super::*;

/// BR-RES-05: `normalize_presentation_item` is a defaulting pass, not an
/// author. Authored layout, font, colour and entity style must survive it.
#[test]
fn presentation_normalization_fills_only_empty_values() {
    let mut authored = PlanItemV2 {
        id: "authored".to_string(),
        kind: "entity_image".to_string(),
        entity_caption: "Ada Lovelace".to_string(),
        entity_style_id: "premium_portrait_frame_v1".to_string(),
        caption_font_family: "authored_serif".to_string(),
        caption_color: "#112233".to_string(),
        caption_layout: "beside".to_string(),
        ..Default::default()
    };
    normalize_presentation_item(&mut authored);
    assert_eq!("premium_portrait_frame_v1", authored.entity_style_id);
    assert_eq!("authored_serif", authored.caption_font_family);
    assert_eq!("#112233", authored.caption_color);
    assert_eq!("beside", authored.caption_layout);

    let mut empty = PlanItemV2 {
        id: "empty".to_string(),
        kind: "entity_image".to_string(),
        entity_caption: "Ada Lovelace".to_string(),
        ..Default::default()
    };
    normalize_presentation_item(&mut empty);
    assert_eq!("premium_below_random_v1", empty.entity_style_id);
    assert_eq!(PLAYFAIR_RUNTIME_FAMILY, empty.caption_font_family);
    assert_eq!("below", empty.caption_layout);
}
