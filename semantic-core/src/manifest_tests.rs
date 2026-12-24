use super::{validate_predicate, ConsolidatedFact};

#[test]
fn predicate_is_validated_in_one_place() {
    assert!(validate_predicate("located_in").is_ok());
    assert!(validate_predicate("inaugurated_year").is_ok());
    assert!(validate_predicate("Not A Predicate").is_err());
    assert!(validate_predicate("").is_err());
}

#[test]
fn unknown_predicate_on_the_wire_fails_explicitly() {
    let wire = r#"{
        "id":"cf_1","fact_key":"k","fact_ids":[],
        "subject_entity_id":"entity_01","predicate":"Bad Predicate",
        "status":"asserted","importance":1.0,"scene_ids":[],
        "sentence_index":0,"evidence":"x","start_byte":0,"end_byte":1,
        "evidence_start_byte":0,"evidence_end_byte":1
    }"#;
    let err = serde_json::from_str::<ConsolidatedFact>(wire)
        .expect_err("an invalid predicate must fail the deserialization");
    assert!(err.to_string().contains("lower_snake_case"), "{err}");
}

#[test]
fn empty_normalized_fields_fail_the_deserialization() {
    let base = |norm: &str| {
        format!(
            r#"{{
            "id":"cf_1","fact_key":"k","fact_ids":[],
            "subject_entity_id":"entity_01","predicate":"located_in",
            "normalized_value":"{norm}",
            "status":"asserted","importance":1.0,"scene_ids":[],
            "sentence_index":0,"evidence":"x","start_byte":0,"end_byte":1,
            "evidence_start_byte":0,"evidence_end_byte":1
        }}"#
        )
    };
    if let Err(err) = serde_json::from_str::<ConsolidatedFact>(&base("x")) {
        panic!("valid fact rejected: {err}");
    }
    assert!(serde_json::from_str::<ConsolidatedFact>(&base("")).is_err());
}
