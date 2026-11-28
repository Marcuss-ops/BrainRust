//! Fail-closed validation of an editorial composition.
//!
//! The rules and the codes are the same as the Go contract in PipelineGen and
//! as the shared corpus in `contracts/editorial-composition-v1`: a fixture that
//! is accepted there must be accepted here, and a rejected fixture must fail
//! with the same code.

use std::collections::{BTreeMap, BTreeSet};

use super::capabilities::{TARGET_DATE, TARGET_MAP, TARGET_MAP_CALLOUT, TARGET_PHRASE};
use super::{
    Attachment, ChartMember, ChartPoint, Composition, DateMember, EntityMember, Error, MapCallout,
    MapMember, Member, PhraseMember, SummaryMember, BACKGROUND_INDEPENDENT, BACKGROUND_INHERIT,
    BACKGROUND_SNAPSHOT, CALLOUT_PHOTO, CHAPTER_AUTO, CHAPTER_EXPLICIT, CHAPTER_OFF, CHAPTER_ONLY,
    CONNECTOR_LEADER, CONNECTOR_NONE, GROUNDING_AUTHORED, GROUNDING_TRANSCRIPT, HOLD_HANDOFF,
    HOLD_PERSIST, REVEAL_PROGRESSIVE, REVEAL_REPLACE, ROLE_CAPTION, ROLE_DATE, ROLE_METRIC,
    SCHEMA_VERSION, STYLE_DOCUMENTARY, STYLE_EDITORIAL_MINIMAL,
};
use super::{Catalog, MotionCapability};

const CHART_LAYOUTS: [&str; 9] = [
    "animated_bar_comparison",
    "bar_comparison",
    "animated_line",
    "timeline_growth",
    "qualified_growth",
    "ranking_bar",
    "before_after_metric",
    "segmented_total_bar",
    "radial_percentage",
];

struct MemberContext {
    ids: BTreeSet<String>,
    kinds: BTreeMap<String, String>,
    persistent: BTreeSet<String>,
    link_orders: BTreeMap<String, BTreeMap<i64, String>>,
    date_members: usize,
    date_attached: bool,
}

impl Composition {
    /// Runs every contract rule and returns the first rejection. The catalog is
    /// required: an unresolved motion fails closed instead of being skipped.
    pub fn validate(&self, catalog: &Catalog) -> Result<(), Error> {
        self.validate_composition()?;
        let context = self.validate_members(catalog)?;
        self.validate_background(&context)?;
        self.validate_cross_member_rules(&context)?;
        self.validate_chapter()
    }

    fn validate_composition(&self) -> Result<(), Error> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(Error::new(
                "unsupported_schema",
                "schema_version",
                self.schema_version.clone(),
            ));
        }
        if self.composition_id.trim().is_empty() {
            return Err(Error::new("missing_field", "composition_id", ""));
        }
        if self.scene_id.trim().is_empty() {
            return Err(Error::new("missing_field", "scene_id", ""));
        }
        if self.window.start_us < 0 || self.window.duration_us <= 0 {
            return Err(Error::new(
                "invalid_window",
                "window",
                format!(
                    "start={} duration={}",
                    self.window.start_us, self.window.duration_us
                ),
            ));
        }
        Ok(())
    }

    fn validate_members(&self, catalog: &Catalog) -> Result<MemberContext, Error> {
        let mut context = MemberContext {
            ids: BTreeSet::new(),
            kinds: BTreeMap::new(),
            persistent: BTreeSet::new(),
            link_orders: BTreeMap::new(),
            date_members: 0,
            date_attached: false,
        };
        for (index, member) in self.members.iter().enumerate() {
            let path = format!("members[{index}]");
            let base = member.base();
            let id = base.member_id.trim().to_string();
            if id.is_empty() {
                return Err(Error::new("missing_field", format!("{path}.member_id"), ""));
            }
            if context.ids.contains(&id) {
                return Err(Error::new(
                    "duplicate_member",
                    format!("{path}.member_id"),
                    id,
                ));
            }
            context.ids.insert(id.clone());
            context.kinds.insert(id.clone(), base.kind.clone());
            if base.duration_us <= 0 {
                return Err(Error::new(
                    "invalid_window",
                    format!("{path}.duration_us"),
                    base.duration_us.to_string(),
                ));
            }
            if base.start_us < self.window.start_us
                || base.start_us + base.duration_us > self.window.end_us()
            {
                return Err(Error::new(
                    "member_outside_window",
                    &path,
                    format!(
                        "[{},{}) outside [{},{})",
                        base.start_us,
                        base.start_us + base.duration_us,
                        self.window.start_us,
                        self.window.end_us()
                    ),
                ));
            }
            if base.persistent {
                context.persistent.insert(id.clone());
            }
            validate_link(&base, &path, &mut context.link_orders)?;
            if base.link.is_some() && base.kind == "map" {
                return Err(Error::new(
                    "map_chain_forbidden",
                    format!("{path}.link"),
                    "a map owns the full georeferenced canvas",
                ));
            }
            validate_motion(catalog, &base, &path)?;
            match member {
                Member::Phrase(phrase) => validate_phrase(catalog, phrase, &path)?,
                Member::Entity(entity) => {
                    validate_entity(catalog, entity, &path, &mut context)?;
                }
                Member::Chart(chart) => validate_chart(chart, &path)?,
                Member::Map(map) => validate_map(catalog, map, &path)?,
                Member::Summary(summary) => validate_summary(summary, &path, &self.window)?,
                Member::Date(date) => {
                    context.date_members += 1;
                    validate_date_member(catalog, date, &path)?;
                }
            }
        }
        Ok(context)
    }

    fn validate_background(&self, context: &MemberContext) -> Result<(), Error> {
        let Some(background) = self.background.as_ref() else {
            return Ok(());
        };
        match background.mode.as_str() {
            BACKGROUND_INDEPENDENT => {
                if !background.source_member_id.is_empty() || background.snapshot.is_some() {
                    return Err(Error::new(
                        "background_source_unexpected",
                        "background",
                        background.mode.clone(),
                    ));
                }
            }
            BACKGROUND_INHERIT => {
                let source = background.source_member_id.trim();
                if source.is_empty() {
                    return Err(Error::new(
                        "background_source_missing",
                        "background.source_member_id",
                        "",
                    ));
                }
                if !context.ids.contains(source) {
                    return Err(Error::new(
                        "background_source_missing",
                        "background.source_member_id",
                        source.to_string(),
                    ));
                }
                if !context.persistent.contains(source) {
                    return Err(Error::new(
                        "background_source_not_persistent",
                        "background.source_member_id",
                        source.to_string(),
                    ));
                }
                let kind = context.kinds.get(source).map(String::as_str).unwrap_or("");
                if kind != "entity" {
                    return Err(Error::new(
                        "background_source_not_persistent",
                        "background.source_member_id",
                        format!("{source} is a {kind}"),
                    ));
                }
                if background.snapshot.is_some() {
                    return Err(Error::new(
                        "background_source_unexpected",
                        "background.snapshot",
                        background.mode.clone(),
                    ));
                }
            }
            BACKGROUND_SNAPSHOT => {
                if !background.source_member_id.is_empty() {
                    return Err(Error::new(
                        "background_source_unexpected",
                        "background.source_member_id",
                        background.mode.clone(),
                    ));
                }
                let Some(snapshot) = background.snapshot.as_ref() else {
                    return Err(Error::new(
                        "snapshot_not_content_addressed",
                        "background.snapshot",
                        "",
                    ));
                };
                if snapshot.asset_id.trim().is_empty() || !is_hex64(&snapshot.sha256) {
                    return Err(Error::new(
                        "snapshot_not_content_addressed",
                        "background.snapshot",
                        "",
                    ));
                }
            }
            other => {
                return Err(Error::new(
                    "background_mode_invalid",
                    "background.mode",
                    other,
                ));
            }
        }
        Ok(())
    }

    fn validate_cross_member_rules(&self, context: &MemberContext) -> Result<(), Error> {
        if context.date_attached && context.date_members > 0 {
            return Err(Error::new(
                "duplicate_date_overlay",
                "members",
                "a date is attached and also standalone",
            ));
        }
        Ok(())
    }

    fn validate_chapter(&self) -> Result<(), Error> {
        let Some(chapter) = self.chapter.as_ref() else {
            return Ok(());
        };
        match chapter.style_family.as_str() {
            "" | STYLE_DOCUMENTARY | STYLE_EDITORIAL_MINIMAL => {}
            other => {
                return Err(Error::new(
                    "chapter_style_unsupported",
                    "chapter.style_family",
                    other,
                ));
            }
        }
        match chapter.mode.as_str() {
            CHAPTER_OFF => {
                if !chapter.titles.is_empty() {
                    return Err(Error::new(
                        "chapter_titles_unexpected",
                        "chapter.titles",
                        chapter.mode.clone(),
                    ));
                }
                return Ok(());
            }
            CHAPTER_AUTO => {
                if chapter.grounding != GROUNDING_TRANSCRIPT {
                    return Err(Error::new(
                        "chapter_grounding_invalid",
                        "chapter.grounding",
                        chapter.grounding.clone(),
                    ));
                }
            }
            CHAPTER_EXPLICIT => {
                if chapter.grounding != GROUNDING_AUTHORED {
                    return Err(Error::new(
                        "chapter_grounding_invalid",
                        "chapter.grounding",
                        chapter.grounding.clone(),
                    ));
                }
            }
            CHAPTER_ONLY => {
                if !self.members.is_empty() {
                    return Err(Error::new(
                        "chapter_only_has_members",
                        "members",
                        format!("{} members", self.members.len()),
                    ));
                }
                if chapter.grounding != GROUNDING_AUTHORED
                    && chapter.grounding != GROUNDING_TRANSCRIPT
                {
                    return Err(Error::new(
                        "chapter_grounding_invalid",
                        "chapter.grounding",
                        chapter.grounding.clone(),
                    ));
                }
            }
            other => {
                return Err(Error::new(
                    "unsupported_chapter_mode",
                    "chapter.mode",
                    other,
                ));
            }
        }
        if chapter.duration_ms <= 0 {
            return Err(Error::new(
                "chapter_duration_invalid",
                "chapter.duration_ms",
                chapter.duration_ms.to_string(),
            ));
        }
        if chapter.grounding == GROUNDING_AUTHORED {
            if chapter.titles.is_empty() {
                return Err(Error::new("chapter_titles_missing", "chapter.titles", ""));
            }
        } else if !chapter.titles.is_empty() {
            return Err(Error::new(
                "chapter_titles_unexpected",
                "chapter.titles",
                "transcript grounding picks the title",
            ));
        }
        let mut numbers = BTreeSet::new();
        for (index, title) in chapter.titles.iter().enumerate() {
            let path = format!("chapter.titles[{index}]");
            if title.scene_id.trim().is_empty() {
                return Err(Error::new(
                    "chapter_title_invalid",
                    format!("{path}.scene_id"),
                    "",
                ));
            }
            if title.title.trim().is_empty() {
                return Err(Error::new(
                    "chapter_title_invalid",
                    format!("{path}.title"),
                    "",
                ));
            }
            if title.chapter_number < 1 {
                return Err(Error::new(
                    "chapter_title_invalid",
                    format!("{path}.chapter_number"),
                    title.chapter_number.to_string(),
                ));
            }
            if !numbers.insert(title.chapter_number) {
                return Err(Error::new(
                    "chapter_title_invalid",
                    format!("{path}.chapter_number"),
                    title.chapter_number.to_string(),
                ));
            }
        }
        Ok(())
    }
}

fn validate_link(
    base: &super::MemberBase,
    path: &str,
    link_orders: &mut BTreeMap<String, BTreeMap<i64, String>>,
) -> Result<(), Error> {
    let Some(link) = base.link.as_ref() else {
        return Ok(());
    };
    let group_id = link.group_id.trim().to_string();
    if group_id.is_empty() {
        return Err(Error::new(
            "missing_field",
            format!("{path}.link.group_id"),
            "",
        ));
    }
    if link.order < 1 {
        return Err(Error::new(
            "missing_field",
            format!("{path}.link.order"),
            link.order.to_string(),
        ));
    }
    if link.hold != HOLD_HANDOFF && link.hold != HOLD_PERSIST {
        return Err(Error::new(
            "missing_field",
            format!("{path}.link.hold"),
            link.hold.clone(),
        ));
    }
    let orders = link_orders.entry(group_id).or_default();
    if let Some(other) = orders.get(&link.order) {
        return Err(Error::new(
            "link_order_duplicate",
            format!("{path}.link.order"),
            other.clone(),
        ));
    }
    orders.insert(link.order, base.member_id.clone());
    Ok(())
}

fn validate_motion(catalog: &Catalog, base: &super::MemberBase, path: &str) -> Result<(), Error> {
    let motion_id = base.motion_id.trim();
    if motion_id.is_empty() {
        if base.link.is_some() {
            return Err(Error::new("missing_field", format!("{path}.motion_id"), ""));
        }
        return Ok(());
    }
    let Some(capability) = catalog.lookup(motion_id) else {
        return Err(Error::new(
            "motion_not_in_catalog",
            format!("{path}.motion_id"),
            motion_id,
        ));
    };
    if let Some(link) = base.link.as_ref() {
        if !capability.supports_chain || !capability.supports_shared_canvas {
            return Err(Error::new(
                "motion_not_chain_capable",
                format!("{path}.motion_id"),
                motion_id,
            ));
        }
        if link.hold == HOLD_PERSIST && !catalog.hold_capable(motion_id, base.duration_us) {
            return Err(Error::new(
                "motion_not_hold_capable",
                format!("{path}.link.hold"),
                format!("{motion_id}/{}us", base.duration_us),
            ));
        }
    }
    Ok(())
}

fn target_of<'a>(
    catalog: &'a Catalog,
    motion_id: &str,
    path: &str,
) -> Result<&'a MotionCapability, Error> {
    catalog.lookup(motion_id).ok_or_else(|| {
        Error::new(
            "motion_not_in_catalog",
            format!("{path}.motion_id"),
            motion_id,
        )
    })
}

fn validate_phrase(catalog: &Catalog, member: &PhraseMember, path: &str) -> Result<(), Error> {
    if member.text.trim().is_empty() {
        return Err(Error::new("missing_field", format!("{path}.text"), ""));
    }
    if member.lane != "short" && member.lane != "long" {
        return Err(Error::new(
            "lane_invalid",
            format!("{path}.lane"),
            member.lane.clone(),
        ));
    }
    if !member.motion_id.is_empty() {
        let capability = target_of(catalog, &member.motion_id, path)?;
        if capability.target != TARGET_PHRASE {
            return Err(Error::new(
                "motion_target_mismatch",
                format!("{path}.motion_id"),
                format!("{}/{}", member.motion_id, capability.target),
            ));
        }
    }
    Ok(())
}

fn validate_entity(
    catalog: &Catalog,
    member: &EntityMember,
    path: &str,
    context: &mut MemberContext,
) -> Result<(), Error> {
    if member.entity_id.trim().is_empty() {
        return Err(Error::new("missing_field", format!("{path}.entity_id"), ""));
    }
    if let Some(asset) = member.asset.as_ref() {
        if asset.asset_id.trim().is_empty() {
            return Err(Error::new(
                "missing_field",
                format!("{path}.asset.asset_id"),
                "",
            ));
        }
        if !asset.sha256.is_empty() && !is_hex64(&asset.sha256) {
            return Err(Error::new(
                "asset_digest_invalid",
                format!("{path}.asset.sha256"),
                asset.sha256.clone(),
            ));
        }
    }
    let mut seen = BTreeSet::new();
    for (index, attachment) in member.attachments.iter().enumerate() {
        let attachment_path = format!("{path}.attachments[{index}]");
        let id = attachment.attachment_id.trim().to_string();
        if !id.is_empty() && !seen.insert(id.clone()) {
            return Err(Error::new(
                "duplicate_attachment",
                format!("{attachment_path}.attachment_id"),
                id,
            ));
        }
        validate_attachment(catalog, attachment, &attachment_path, context)?;
    }
    Ok(())
}

fn validate_attachment(
    catalog: &Catalog,
    attachment: &Attachment,
    path: &str,
    context: &mut MemberContext,
) -> Result<(), Error> {
    match attachment.role.as_str() {
        ROLE_DATE => {
            if !is_date_value(&attachment.value) {
                return Err(Error::new(
                    "attachment_value_invalid",
                    format!("{path}.value"),
                    attachment.value.clone(),
                ));
            }
            context.date_attached = true;
        }
        ROLE_METRIC => {
            if attachment.value.trim().is_empty() {
                return Err(Error::new("missing_field", format!("{path}.value"), ""));
            }
            if attachment.unit.trim().is_empty() {
                return Err(Error::new("missing_field", format!("{path}.unit"), ""));
            }
        }
        ROLE_CAPTION => {
            if attachment.value.trim().is_empty() {
                return Err(Error::new("missing_field", format!("{path}.value"), ""));
            }
        }
        other => {
            return Err(Error::new(
                "unsupported_attachment_role",
                format!("{path}.role"),
                other,
            ));
        }
    }
    if !attachment.position.is_empty() && !valid_position(&attachment.position) {
        return Err(Error::new(
            "attachment_position_invalid",
            format!("{path}.position"),
            attachment.position.clone(),
        ));
    }
    if let Some(evidence) = attachment.evidence.as_ref() {
        if evidence.text.trim().is_empty() {
            return Err(Error::new(
                "attachment_evidence_invalid",
                format!("{path}.evidence.text"),
                "",
            ));
        }
    }
    let motion_id = attachment.motion_id.trim();
    if !motion_id.is_empty() {
        let Some(capability) = catalog.lookup(motion_id) else {
            return Err(Error::new(
                "motion_not_in_catalog",
                format!("{path}.motion_id"),
                motion_id,
            ));
        };
        if capability.target != attachment.role {
            return Err(Error::new(
                "motion_target_mismatch",
                format!("{path}.motion_id"),
                format!("{motion_id}/{}", capability.target),
            ));
        }
    }
    Ok(())
}

fn validate_chart(member: &ChartMember, path: &str) -> Result<(), Error> {
    if member.subject.trim().is_empty() {
        return Err(Error::new("missing_field", format!("{path}.subject"), ""));
    }
    if member.metric.trim().is_empty() {
        return Err(Error::new("missing_field", format!("{path}.metric"), ""));
    }
    let unit = member.unit.trim();
    if unit.is_empty() {
        return Err(Error::new(
            "chart_unit_missing",
            format!("{path}.unit"),
            "a chart keeps its unit or it is not a chart",
        ));
    }
    if !CHART_LAYOUTS.contains(&member.layout.as_str()) {
        return Err(Error::new(
            "unsupported_chart_layout",
            format!("{path}.layout"),
            member.layout.clone(),
        ));
    }
    if !member.series.is_empty() {
        if !member.points.is_empty() {
            return Err(Error::new(
                "chart_series_invalid",
                format!("{path}.points"),
                "a multi-series chart declares its points inside series",
            ));
        }
        let mut seen = BTreeSet::new();
        for (index, series) in member.series.iter().enumerate() {
            let series_path = format!("{path}.series[{index}]");
            let id = series.series_id.trim().to_string();
            if id.is_empty() {
                return Err(Error::new(
                    "chart_series_invalid",
                    format!("{series_path}.series_id"),
                    "",
                ));
            }
            if !seen.insert(id.clone()) {
                return Err(Error::new(
                    "chart_series_invalid",
                    format!("{series_path}.series_id"),
                    id,
                ));
            }
            validate_points(&series.points, unit, &format!("{series_path}.points"))?;
        }
        return Ok(());
    }
    if member.points.is_empty() {
        return Err(Error::new(
            "chart_points_missing",
            format!("{path}.points"),
            "",
        ));
    }
    validate_points(&member.points, unit, &format!("{path}.points"))
}

fn validate_points(points: &[ChartPoint], unit: &str, path: &str) -> Result<(), Error> {
    if points.is_empty() {
        return Err(Error::new("chart_points_missing", path, ""));
    }
    let mut seen = BTreeSet::new();
    for (index, point) in points.iter().enumerate() {
        let point_path = format!("{path}[{index}]");
        let period = point.period.trim().to_string();
        if period.is_empty() {
            return Err(Error::new(
                "chart_point_invalid",
                format!("{point_path}.period"),
                "",
            ));
        }
        if point.value.is_none() {
            return Err(Error::new(
                "chart_point_invalid",
                format!("{point_path}.value"),
                "missing value",
            ));
        }
        let point_unit = point.unit.trim();
        if !point_unit.is_empty() && point_unit != unit {
            return Err(Error::new(
                "chart_point_invalid",
                format!("{point_path}.unit"),
                format!("{point_unit} != {unit}"),
            ));
        }
        if !seen.insert(period.clone()) {
            return Err(Error::new(
                "chart_duplicate_period",
                format!("{point_path}.period"),
                period,
            ));
        }
    }
    Ok(())
}

fn validate_map(catalog: &Catalog, member: &MapMember, path: &str) -> Result<(), Error> {
    if member.pins.is_empty() {
        return Err(Error::new("map_pins_missing", format!("{path}.pins"), ""));
    }
    if !member.motion_id.is_empty() {
        let capability = target_of(catalog, &member.motion_id, path)?;
        if capability.target != TARGET_MAP {
            return Err(Error::new(
                "motion_target_mismatch",
                format!("{path}.motion_id"),
                format!("{}/{}", member.motion_id, capability.target),
            ));
        }
    }
    let mut seen = BTreeSet::new();
    for (index, pin) in member.pins.iter().enumerate() {
        let pin_path = format!("{path}.pins[{index}]");
        let id = pin.pin_id.trim().to_string();
        if id.is_empty() {
            return Err(Error::new(
                "map_pin_invalid",
                format!("{pin_path}.pin_id"),
                "",
            ));
        }
        if !seen.insert(id.clone()) {
            return Err(Error::new(
                "duplicate_map_pin",
                format!("{pin_path}.pin_id"),
                id,
            ));
        }
        if pin.latitude < -90.0
            || pin.latitude > 90.0
            || pin.longitude < -180.0
            || pin.longitude > 180.0
        {
            return Err(Error::new(
                "map_pin_invalid",
                &pin_path,
                format!("lat={} lon={}", pin.latitude, pin.longitude),
            ));
        }
        if let Some(callout) = pin.callout.as_ref() {
            validate_callout(catalog, callout, &format!("{pin_path}.callout"))?;
        }
    }
    Ok(())
}

fn validate_callout(catalog: &Catalog, callout: &MapCallout, path: &str) -> Result<(), Error> {
    if callout.kind != CALLOUT_PHOTO {
        return Err(Error::new(
            "map_callout_invalid",
            format!("{path}.kind"),
            callout.kind.clone(),
        ));
    }
    let Some(asset) = callout.asset.as_ref() else {
        return Err(Error::new(
            "map_callout_asset_unverified",
            format!("{path}.asset"),
            "",
        ));
    };
    if asset.asset_id.trim().is_empty() || !is_hex64(&asset.sha256) {
        return Err(Error::new(
            "map_callout_asset_unverified",
            format!("{path}.asset.sha256"),
            asset.sha256.clone(),
        ));
    }
    match callout.connector.as_str() {
        "" | CONNECTOR_LEADER | CONNECTOR_NONE => {}
        other => {
            return Err(Error::new(
                "unsupported_callout_connector",
                format!("{path}.connector"),
                other,
            ));
        }
    }
    match callout.placement.as_str() {
        "" | "auto" | "left" | "right" | "above" | "below" => {}
        other => {
            return Err(Error::new(
                "unsupported_callout_placement",
                format!("{path}.placement"),
                other,
            ));
        }
    }
    let choreography = callout.choreography.trim();
    if choreography.is_empty() {
        return Err(Error::new(
            "missing_field",
            format!("{path}.choreography"),
            "",
        ));
    }
    match catalog.lookup(choreography) {
        Some(capability) if capability.target == TARGET_MAP_CALLOUT => {}
        _ => {
            return Err(Error::new(
                "callout_choreography_unknown",
                format!("{path}.choreography"),
                choreography,
            ));
        }
    }
    if let Some(evidence) = callout.evidence.as_ref() {
        if evidence.text.trim().is_empty() {
            return Err(Error::new(
                "attachment_evidence_invalid",
                format!("{path}.evidence.text"),
                "",
            ));
        }
    }
    Ok(())
}

fn validate_summary(
    member: &SummaryMember,
    path: &str,
    window: &super::Window,
) -> Result<(), Error> {
    if member.reveal != REVEAL_PROGRESSIVE && member.reveal != REVEAL_REPLACE {
        return Err(Error::new(
            "summary_reveal_invalid",
            format!("{path}.reveal"),
            member.reveal.clone(),
        ));
    }
    if member.points.len() < 2 {
        return Err(Error::new(
            "summary_points_insufficient",
            format!("{path}.points"),
            member.points.len().to_string(),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut previous_end = 0i64;
    for (index, point) in member.points.iter().enumerate() {
        let point_path = format!("{path}.points[{index}]");
        let text = point.text.trim().to_string();
        if text.is_empty() {
            return Err(Error::new(
                "missing_field",
                format!("{point_path}.text"),
                "",
            ));
        }
        if point.duration_us <= 0 {
            return Err(Error::new(
                "invalid_window",
                format!("{point_path}.duration_us"),
                point.duration_us.to_string(),
            ));
        }
        if point.start_us < window.start_us || point.start_us + point.duration_us > window.end_us()
        {
            return Err(Error::new("member_outside_window", &point_path, ""));
        }
        if !seen.insert(normalize_text(&text)) {
            return Err(Error::new(
                "summary_duplicate_text",
                format!("{point_path}.text"),
                text,
            ));
        }
        if member.reveal == REVEAL_PROGRESSIVE && index > 0 && point.start_us < previous_end {
            return Err(Error::new(
                "summary_overlap",
                format!("{point_path}.start_us"),
                format!("{} < {}", point.start_us, previous_end),
            ));
        }
        previous_end = point.start_us + point.duration_us;
    }
    Ok(())
}

fn validate_date_member(catalog: &Catalog, member: &DateMember, path: &str) -> Result<(), Error> {
    if !is_date_value(&member.value) {
        return Err(Error::new(
            "attachment_value_invalid",
            format!("{path}.value"),
            member.value.clone(),
        ));
    }
    if !member.position.is_empty() && !valid_position(&member.position) {
        return Err(Error::new(
            "attachment_position_invalid",
            format!("{path}.position"),
            member.position.clone(),
        ));
    }
    if !member.motion_id.is_empty() {
        let capability = target_of(catalog, &member.motion_id, path)?;
        if capability.target != TARGET_DATE {
            return Err(Error::new(
                "motion_target_mismatch",
                format!("{path}.motion_id"),
                format!("{}/{}", member.motion_id, capability.target),
            ));
        }
    }
    Ok(())
}

fn valid_position(position: &str) -> bool {
    matches!(position, "auto" | "below" | "above" | "badge" | "side")
}

fn is_hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn is_date_value(value: &str) -> bool {
    let trimmed = value.trim();
    let bytes = trimmed.as_bytes();
    if !(3..=4).contains(&bytes.len()) && !(7..=10).contains(&bytes.len()) {
        return false;
    }
    let parts: Vec<&str> = trimmed.split('-').collect();
    match parts.as_slice() {
        [year] => {
            !year.is_empty() && year.len() >= 3 && year.bytes().all(|byte| byte.is_ascii_digit())
        }
        [year, month] => {
            year.len() == 4
                && month.len() == 2
                && year.bytes().all(|byte| byte.is_ascii_digit())
                && month.bytes().all(|byte| byte.is_ascii_digit())
        }
        [year, month, day] => {
            year.len() == 4
                && month.len() == 2
                && day.len() == 2
                && year.bytes().all(|byte| byte.is_ascii_digit())
                && month.bytes().all(|byte| byte.is_ascii_digit())
                && day.bytes().all(|byte| byte.is_ascii_digit())
        }
        _ => false,
    }
}

fn normalize_text(text: &str) -> String {
    text.split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}
