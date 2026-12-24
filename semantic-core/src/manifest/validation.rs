use serde::Deserialize;

/// Fact predicates are an open set driven by the lexicons: the field stays a
/// string, but the wire shape is validated in one place instead of every
/// consumer re-checking it.
pub fn validate_predicate(predicate: &str) -> Result<(), String> {
    if predicate.is_empty() {
        return Err("fact predicate is empty".to_string());
    }
    if !predicate.chars().all(|character| {
        character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
    }) {
        return Err(format!(
            "fact predicate `{predicate}` must be lower_snake_case"
        ));
    }
    Ok(())
}

pub(crate) fn deserialize_predicate<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let predicate = String::deserialize(deserializer)?;
    validate_predicate(&predicate).map_err(serde::de::Error::custom)?;
    Ok(predicate)
}

/// Non-empty string validator for the open normalized fields
/// (`normalized_value`, `normalized_date`, `subject_entity_id`): the shape is
/// asserted at the boundary, the value stays a string because its domain is
/// open.
pub(crate) fn validate_nonempty<'de, D>(
    deserializer: D,
    field: &'static str,
) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    if value.is_empty() {
        return Err(serde::de::Error::custom(format!("{field} is empty")));
    }
    Ok(value)
}

pub(crate) fn deserialize_subject_entity_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    validate_nonempty(deserializer, "subject_entity_id")
}

pub(crate) fn deserialize_optional_nonempty<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    match value {
        Some(text) if text.is_empty() => Err(serde::de::Error::custom("normalized field is empty")),
        other => Ok(other),
    }
}

/// A fact status is produced by several classifiers (facts, roles, relations)
/// and is an open set, so it stays a string. The wire shape is validated in
/// one place instead of every consumer re-checking it.
pub fn validate_fact_status(status: &str) -> Result<(), String> {
    if status.is_empty() {
        return Err("fact status is empty".to_string());
    }
    if !status
        .chars()
        .all(|character| character.is_ascii_lowercase() || character == '_')
    {
        return Err(format!("fact status `{status}` must be lower_snake_case"));
    }
    Ok(())
}

pub(crate) fn deserialize_fact_status<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let status = String::deserialize(deserializer)?;
    validate_fact_status(&status).map_err(serde::de::Error::custom)?;
    Ok(status)
}

/// Recipe ids are an open set: new recipes ship with the renderer. The field
/// stays a string, but the wire shape is validated in one place instead of in
/// every consumer.
pub fn validate_recipe(recipe: &str) -> Result<(), String> {
    if recipe.is_empty() {
        return Err("recipe id is empty".to_string());
    }
    if !recipe.chars().all(|character| {
        character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
    }) {
        return Err(format!("recipe id `{recipe}` must be lower_snake_case"));
    }
    Ok(())
}

pub(crate) fn deserialize_recipe<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let recipe = String::deserialize(deserializer)?;
    validate_recipe(&recipe).map_err(serde::de::Error::custom)?;
    Ok(recipe)
}
