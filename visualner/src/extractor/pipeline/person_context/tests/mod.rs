use super::*;

#[cfg(test)]
mod organization_and_facility_regressions {
    use super::*;

    fn subject_type(language: &str, text: &str, span: &str) -> String {
        let tokens = tokenize(text, language).expect("tokenize");
        let start = text.find(span).expect("span");
        let mut candidates = vec![Candidate {
            text: span.to_string(),
            start,
            end: start + span.len(),
            entity_type: Some("PERSON".to_string()),
        }];
        mark_subject_organizations(&mut candidates, &tokens, text, language);
        candidates
            .iter()
            .find(|candidate| candidate.start == start && candidate.end == start + span.len())
            .and_then(|candidate| candidate.entity_type.clone())
            .expect("candidate type")
    }

    #[test]
    fn facility_heads_accept_preposed_and_postposed_names() {
        for (language, span) in [
            ("en", "Central Stadium"),
            ("en", "Harbour Stadium"),
            ("pl", "Stadion Północny"),
            ("ru", "Стадион Северный"),
        ] {
            assert_eq!(
                values::classify_value_type(span, true, true, true, language),
                "FACILITY",
                "{language}: {span}"
            );
        }
    }

    #[test]
    fn estimate_verbs_type_company_subjects() {
        let cases = [
            (
                "nl",
                "Water Noord raamde een besparing van 29%, terwijl Energie Haven 14% verwachtte.",
                "Water Noord",
            ),
            (
                "id",
                "Perusahaan Air Utara memperkirakan penghematan 30%, sedangkan Energi Pelabuhan memperkirakan 15%.",
                "Air Utara",
            ),
            (
                "id",
                "Perusahaan Air Utara memperkirakan penghematan 30%, sedangkan Energi Pelabuhan memperkirakan 15%.",
                "Energi Pelabuhan",
            ),
            (
                "pl",
                "Biuro Halny oczekiwało oszczędności 27%, natomiast biuro Wiślan podało 42%.",
                "biuro Wiślan",
            ),
            (
                "ru",
                "Бюро Волга ожидало экономию в 25%, а бюро Заря заявляло 41%.",
                "бюро Заря",
            ),
        ];
        for (language, text, span) in cases {
            assert_eq!(
                subject_type(language, text, span),
                "ORG",
                "{language}: {span}"
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn parsed_token(
        text: &str,
        lemma: &str,
        upos: &str,
        dependency: &str,
        id: i32,
        head: i32,
        start: usize,
        end: usize,
    ) -> Token {
        Token {
            text: text.to_string(),
            start,
            end,
            upos: Some(upos.to_string()),
            lemma: Some(lemma.to_string()),
            features: None,
            dependency: Some(dependency.to_string()),
            id: Some(id),
            head: Some(head),
            sentence_id: Some(1),
        }
    }

    #[test]
    fn demonym_adjective_attached_to_a_noun_is_not_a_person_name() {
        let tokens = vec![
            parsed_token("South", "South", "PROPN", "compound", 1, 2, 0, 5),
            parsed_token("Korean", "Korean", "ADJ", "amod", 2, 4, 6, 12),
            parsed_token("music", "music", "NOUN", "root", 4, 0, 13, 18),
        ];
        let entity = VisualEntity {
            text: "South Korean".to_string(),
            r#type: "PERSON".to_string(),
            score: 0.8,
            start: 0,
            end: 12,
            evidence: "South Korean".to_string(),
        };
        let entities = demote_compound_persons(vec![entity], &tokens, "en");
        assert_eq!(entities[0].r#type, "VISUAL_CONCEPT");

        let fragments = vec![
            VisualEntity {
                text: "South".to_string(),
                r#type: "PERSON".to_string(),
                score: 0.8,
                start: 0,
                end: 5,
                evidence: "South".to_string(),
            },
            VisualEntity {
                text: "Korean".to_string(),
                r#type: "PERSON".to_string(),
                score: 0.8,
                start: 6,
                end: 12,
                evidence: "Korean".to_string(),
            },
        ];
        let demoted = demote_compound_persons(fragments, &tokens, "en");
        assert!(demoted
            .iter()
            .all(|fragment| fragment.r#type == "VISUAL_CONCEPT"));
    }

    #[test]
    fn ambiguous_gazetteer_subject_uses_biographical_verb_and_rejects_copula() {
        let tokens = vec![
            parsed_token("Santiago", "Santiago", "PROPN", "nsubj:pass", 1, 2, 0, 8),
            parsed_token("nació", "nacer", "VERB", "root", 2, 0, 9, 14),
        ];
        let mut candidates = vec![Candidate {
            text: "Santiago".into(),
            start: 0,
            end: 8,
            entity_type: Some("LOCATION".into()),
        }];
        mark_contextual_persons(&mut candidates, &tokens, "es");
        assert_eq!(candidates[0].entity_type.as_deref(), Some("PERSON"));

        let city_tokens = vec![
            parsed_token("Santiago", "Santiago", "PROPN", "nsubj", 1, 2, 0, 8),
            parsed_token("es", "ser", "AUX", "cop", 2, 3, 9, 11),
            parsed_token("capital", "capital", "NOUN", "root", 3, 0, 12, 19),
        ];
        candidates[0].entity_type = Some("LOCATION".into());
        mark_contextual_persons(&mut candidates, &city_tokens, "es");
        assert_eq!(candidates[0].entity_type.as_deref(), Some("LOCATION"));
    }

    #[test]
    fn family_relation_cue_does_not_type_another_place_in_the_sentence() {
        let tokens = vec![
            parsed_token("figlio", "figlio", "NOUN", "root", 1, 0, 0, 6),
            parsed_token("Santiago", "Santiago", "PROPN", "appos", 2, 1, 7, 15),
            parsed_token("viaggiò", "viaggiare", "VERB", "root", 3, 0, 16, 23),
            parsed_token("Milano", "Milano", "PROPN", "obl", 4, 3, 24, 30),
        ];
        let mut candidates = vec![
            Candidate {
                text: "Santiago".into(),
                start: 7,
                end: 15,
                entity_type: Some("LOCATION".into()),
            },
            Candidate {
                text: "Milano".into(),
                start: 24,
                end: 30,
                entity_type: Some("LOCATION".into()),
            },
        ];
        mark_contextual_persons(&mut candidates, &tokens, "it");
        assert_eq!(candidates[0].entity_type.as_deref(), Some("PERSON"));
        assert_eq!(candidates[1].entity_type.as_deref(), Some("LOCATION"));
    }

    #[test]
    fn narrative_location_span_is_narrowed_to_the_source_name_token() {
        let source = "L'arrivo di Santiago non cambiò il contesto.";
        let tokens = vec![
            parsed_token("arrivo", "arrivo", "NOUN", "nsubj", 1, 5, 2, 8),
            parsed_token("di", "di", "ADP", "case", 2, 3, 9, 11),
            parsed_token("Santiago", "Santiago", "PROPN", "nmod", 3, 1, 12, 20),
        ];
        let entity = VisualEntity {
            text: "L'arrivo di Santiago".into(),
            r#type: "LOCATION".into(),
            score: 0.9,
            start: 0,
            end: 20,
            evidence: "L'arrivo di Santiago".into(),
        };
        let promoted =
            promote_person_alias_entities(vec![entity], &ScriptContext::default(), &tokens, "it");
        assert_eq!(promoted.len(), 1);
        assert_eq!(promoted[0].text, "Santiago");
        assert_eq!(&source[promoted[0].start..promoted[0].end], "Santiago");
        assert_eq!(promoted[0].r#type, "VISUAL_CONCEPT");
    }

    #[test]
    fn geographic_class_phrase_is_not_mistaken_for_a_narrative_wrapper() {
        let source = "La città di Santiago è famosa.";
        let tokens = vec![
            parsed_token("città", "città", "NOUN", "nsubj", 2, 6, 3, 9),
            parsed_token("di", "di", "ADP", "case", 3, 4, 10, 12),
            parsed_token("Santiago", "Santiago", "PROPN", "nmod", 4, 2, 13, 21),
        ];
        let entity = VisualEntity {
            text: "città di Santiago".into(),
            r#type: "LOCATION".into(),
            score: 0.9,
            start: 3,
            end: 21,
            evidence: "città di Santiago".into(),
        };
        let promoted =
            promote_person_alias_entities(vec![entity], &ScriptContext::default(), &tokens, "it");
        assert_eq!(promoted[0].text, "città di Santiago");
        assert_eq!(promoted[0].r#type, "LOCATION");
        assert_eq!(
            &source[promoted[0].start..promoted[0].end],
            "città di Santiago"
        );
    }

    #[test]
    fn unique_script_surname_alias_overrides_an_organization_ner_label() {
        let source = "Bernard Arnault leads the group. Arnault developed it.";
        let context = script_person_tokens(&[source], "fr");
        let tokens = vec![parsed_token(
            "Arnault", "Arnault", "PROPN", "nsubj", 1, 2, 0, 7,
        )];
        let entity = VisualEntity {
            text: "Arnault".into(),
            r#type: "ORG".into(),
            score: 0.9,
            start: 0,
            end: 7,
            evidence: "Arnault".into(),
        };

        let promoted = promote_person_alias_entities(vec![entity], &context, &tokens, "fr");

        assert_eq!(promoted[0].r#type, "PERSON");
        assert_eq!(promoted[0].text, "Arnault");
        assert_eq!(
            context.person_surnames.get("arnault").map(String::as_str),
            Some("Bernard Arnault")
        );
    }

    #[test]
    fn explicit_birth_name_cues_join_script_stated_aliases() {
        let english = "King Von, born Dayvon Bennett, shaped the scene.";
        let context = script_person_tokens(&[english], "en");
        assert_eq!(
            context.person_aliases.get("king von").map(String::as_str),
            Some("dayvon bennett")
        );
        assert_eq!(
            context.person_aliases.get("von").map(String::as_str),
            Some("dayvon bennett")
        );

        let spanish = "Bad Bunny, cuyo nombre es Benito Antonio Martínez Ocasio, lanzó música.";
        let context = script_person_tokens(&[spanish], "es");
        assert_eq!(
            context.person_aliases.get("bad bunny").map(String::as_str),
            Some("benito antonio martínez ocasio")
        );

        let acronym = "RM is also known as Kim Namjoon.";
        let context = script_person_tokens(&[acronym], "en");
        assert_eq!(
            context
                .person_aliases
                .get("kim namjoon")
                .map(String::as_str),
            Some("rm")
        );
        assert_eq!(
            context.person_aliases.get("rm").map(String::as_str),
            Some("rm")
        );
        assert_eq!(
            context.person_aliases.get("namjoon").map(String::as_str),
            Some("rm")
        );

        let nickname = "Floyd Mayweather Jr. is a boxer also known by the nickname Money.";
        let context = script_person_tokens(&[nickname], "en");
        assert_eq!(
            context.person_aliases.get("money").map(String::as_str),
            Some("floyd mayweather jr")
        );
        assert_eq!(
            context
                .person_surnames
                .get("mayweather")
                .map(String::as_str),
            Some("Floyd Mayweather Jr")
        );
    }

    #[test]
    fn particle_surname_aliases_keep_the_whole_grounded_span() {
        let italian = "Stefano De Martino ha parlato.";
        let context = script_person_tokens(&[italian], "it");
        assert_eq!(
            context.person_aliases.get("de martino").map(String::as_str),
            Some("stefano de martino")
        );
        let french = "Marine Le Pen a parlé.";
        let context = script_person_tokens(&[french], "fr");
        assert_eq!(
            context.person_aliases.get("le pen").map(String::as_str),
            Some("marine le pen")
        );

        let tokens = tokenize_untyped("Le Pen a parlé.", "fr").unwrap();
        let mentions = context_person_mentions(Vec::new(), &tokens, &context, "fr");
        let people: Vec<&str> = mentions
            .iter()
            .filter(|entity| entity.r#type == "PERSON")
            .map(|entity| entity.text.as_str())
            .collect();
        assert_eq!(people, vec!["Le Pen"]);
    }

    #[test]
    fn adjacent_model_fragments_collapse_to_the_grounded_full_person_name() {
        let source = "Lil Durk worked with another artist.";
        let context = script_person_tokens(&[source], "en");
        let tokens = tokenize_untyped(source, "en").unwrap();
        let fragments = vec!["Lil", "Durk"]
            .into_iter()
            .zip(tokens.iter())
            .map(|(text, token)| VisualEntity {
                text: text.to_string(),
                r#type: "PERSON".to_string(),
                score: 0.8,
                start: token.start,
                end: token.end,
                evidence: text.to_string(),
            })
            .collect();
        let mentions = context_person_mentions(fragments, &tokens, &context, "en");
        let people: Vec<&str> = mentions
            .iter()
            .filter(|entity| entity.r#type == "PERSON")
            .map(|entity| entity.text.as_str())
            .collect();
        assert_eq!(people, vec!["Lil Durk"]);
    }

    #[test]
    fn isolated_title_article_is_not_a_person_alias() {
        let source = "The Eras Tour brought songs to the stage.";
        let context = script_person_tokens(&[source], "en");
        let tokens = tokenize_untyped(source, "en").unwrap();
        let first = &tokens[0];
        let existing = vec![VisualEntity {
            text: first.text.clone(),
            r#type: "PERSON".to_string(),
            score: 0.8,
            start: first.start,
            end: first.end,
            evidence: first.text.clone(),
        }];
        let mentions = context_person_mentions(existing, &tokens, &context, "en");
        assert!(!mentions
            .iter()
            .any(|entity| entity.text == "The" && entity.r#type == "PERSON"));
    }

    #[test]
    fn grounded_alias_retypes_only_an_exact_conflicting_span() {
        let source = "King Von worked with Von. Donald Trump visited Trump Tower.";
        let context = script_person_tokens(&[source], "en");
        let von_start = source.rfind("Von.").unwrap();
        let tower_start = source.find("Trump Tower").unwrap();
        let existing = vec![
            VisualEntity {
                text: "Von".into(),
                r#type: "WORK".into(),
                score: 0.9,
                start: von_start,
                end: von_start + 3,
                evidence: "Von".into(),
            },
            VisualEntity {
                text: "Trump Tower".into(),
                r#type: "FACILITY".into(),
                score: 0.9,
                start: tower_start,
                end: tower_start + "Trump Tower".len(),
                evidence: "Trump Tower".into(),
            },
        ];
        let tokens = tokenize_untyped(source, "en").unwrap();
        let mentions = context_person_mentions(existing, &tokens, &context, "en");
        assert!(mentions
            .iter()
            .any(|entity| entity.text == "Von" && entity.r#type == "PERSON"));
        assert!(!mentions.iter().any(|entity| {
            entity.text == "Trump" && entity.r#type == "PERSON" && entity.start == tower_start
        }));
        assert!(mentions
            .iter()
            .any(|entity| entity.text == "Trump Tower" && entity.r#type == "FACILITY"));
    }

    #[test]
    fn association_verb_and_preposition_correct_a_work_person_homonym() {
        let tokens = vec![
            parsed_token("worked", "work", "VERB", "root", 1, 0, 0, 6),
            parsed_token("with", "with", "ADP", "case", 2, 3, 7, 11),
            parsed_token("Lil", "Lil", "PROPN", "obl", 3, 1, 12, 15),
            parsed_token("Durk", "Durk", "PROPN", "compound", 4, 3, 16, 20),
        ];
        let mut candidates = vec![Candidate {
            text: "Lil Durk".into(),
            start: 12,
            end: 20,
            entity_type: Some("WORK".into()),
        }];

        mark_contextual_persons(&mut candidates, &tokens, "en");

        assert_eq!(candidates[0].entity_type.as_deref(), Some("PERSON"));
    }
}
