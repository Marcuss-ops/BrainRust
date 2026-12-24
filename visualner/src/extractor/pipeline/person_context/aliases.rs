use super::*;

pub(crate) fn extraction_identity_key(entity: &VisualEntity, context: &ScriptContext) -> String {
    if entity.r#type == "PERSON" && entity.text.split_whitespace().count() == 1 {
        let lower = entity.text.to_lowercase();
        if let Some(canonical) = context
            .person_surnames
            .get(&lower)
            .or_else(|| context.person_given_names.get(&lower))
        {
            return format!("PERSON:{}", canonical.to_lowercase());
        }
    }
    entity_identity_key(entity)
}

/// Relabels a bare given name or surname as PERSON when the script itself tied
/// that token to a full personal name in another scene. The evidence is the
/// script's own name, never a global alias list: "Ilary" after "Ilary Blasi"
/// is that person, while a capitalized common noun is left alone.
pub(crate) fn promote_person_alias_entities(
    entities: Vec<VisualEntity>,
    context: &ScriptContext,
    tokens: &[Token],
    language: &str,
) -> Vec<VisualEntity> {
    let capitalized_nouns = semantic_core::lexicon::lexicon()
        .language_profiles
        .capitalized_nouns(language);
    entities
        .into_iter()
        .map(|mut entity| {
            if !matches!(
                entity.r#type.as_str(),
                "VISUAL_CONCEPT" | "LOCATION" | "ORG" | "ORGANIZATION"
            ) {
                return entity;
            }
            // A multi-token surface explicitly tied to a script-stated person
            // by a name cue is a person mention even if statistical NER labels
            // the alias as an organization.
            if context
                .person_aliases
                .contains_key(&entity.text.to_lowercase())
            {
                entity.r#type = "PERSON".to_string();
                return entity;
            }
            // Some statistical NER models return a whole narrative noun
            // phrase as a location ("L'arrivo di Santiago"). If its only
            // proper noun is a source token, narrow the candidate to that
            // exact UTF-8 slice before alias or contextual classification.
            let mut trimmed_narrative_wrapper = false;
            if entity.r#type == "LOCATION" {
                let in_span: Vec<&Token> = tokens
                    .iter()
                    .filter(|token| token.start >= entity.start && token.end <= entity.end)
                    .collect();
                let proper: Vec<&Token> = in_span
                    .iter()
                    .copied()
                    .filter(|token| token.upos.as_deref() == Some("PROPN"))
                    .collect();
                let span_ids: BTreeSet<i32> = in_span.iter().filter_map(|token| token.id).collect();
                let location_head_terms = semantic_core::lexicon::lexicon()
                    .language_profiles
                    .location_head_terms(language);
                let geographic_head = in_span.iter().any(|token| {
                    token.head.is_none_or(|head| !span_ids.contains(&head))
                        && location_head_terms.iter().any(|term| {
                            token
                                .lemma
                                .as_deref()
                                .unwrap_or(&token.text)
                                .eq_ignore_ascii_case(term)
                        })
                });
                // A multi-word name whose first token the tagger did not mark
                // PROPN (hyphenated compounds such as "Friuli-Venezia") is
                // not a narrative wrapper: a wrapper needs a lowercase word
                // around the proper noun ("L'arrivo di Santiago").
                if crate::extractor::location::trim_narrative_wrapper(
                    &in_span,
                    proper.len(),
                    geographic_head,
                ) {
                    let token = proper[0];
                    entity.start = token.start;
                    entity.end = token.end;
                    entity.text = token.text.clone();
                    entity.evidence = token.text.clone();
                    trimmed_narrative_wrapper = true;
                }
                if entity.text.split_whitespace().count() == 1 {
                    let mut candidate = Candidate {
                        text: entity.text.clone(),
                        start: entity.start,
                        end: entity.end,
                        entity_type: Some("LOCATION".to_string()),
                    };
                    mark_contextual_persons(std::slice::from_mut(&mut candidate), tokens, language);
                    if candidate.entity_type.as_deref() == Some("PERSON") {
                        entity.r#type = "PERSON".to_string();
                    }
                }
                if trimmed_narrative_wrapper && entity.r#type == "LOCATION" {
                    // The source span was an event phrase, not a place name.
                    // Keep the corrected token mention available for later
                    // alias evidence, but prevent it from reaching place cards.
                    entity.r#type = "VISUAL_CONCEPT".to_string();
                }
            }
            if entity.text.split_whitespace().count() != 1 {
                return entity;
            }
            let lower = entity.text.to_lowercase();
            // Only the LEADING token is promoted. The trailing token of a
            // two-word run is too often a common noun ("Historische
            // Fahrzeuge" -> "fahrzeuge") and would invent a person.
            // A bare surname the script already tied to one full name
            // ("Armstrong" after "Neil Armstrong") is that person too.
            // German capitalizes every noun, so a script run can seed a common
            // noun as a pseudo given name ("Marken", "Fahrzeuge"). There the
            // promotion needs the curated given-name list as well.
            if entity.r#type == "VISUAL_CONCEPT"
                && capitalized_nouns
                && !tokens.iter().any(|token| {
                    token.start == entity.start && token.upos.as_deref() == Some("PROPN")
                })
            {
                return entity;
            }
            let known = context.person_given_names.contains_key(&lower)
                || context.person_surnames.contains_key(&lower);
            if !known {
                return entity;
            }
            if values::curated_typed_entity(&entity.text).is_some_and(|kind| kind != "PERSON") {
                return entity;
            }
            // German capitalizes every noun, so a GeoNames homograph
            // ("Marken", "Fahrzeuge") is no evidence of a person there.
            if entity.r#type == "LOCATION" && capitalized_nouns {
                return entity;
            }
            // A curated place seed is explicit knowledge and outranks a
            // same-spelled surname. Only the GeoNames homograph ("Armstrong"
            // is also a town in Iowa) yields to the script's own name evidence.
            if entity.r#type == "LOCATION"
                && semantic_core::lexicon::lexicon()
                    .gazetteer
                    .locations
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&entity.text))
            {
                return entity;
            }
            entity.r#type = "PERSON".to_string();
            entity
        })
        .collect()
}

/// Collects the tokens of every multi-token capitalized run in the script.
/// Tokenization uses the same ICU rules as extraction, so no per-language
/// list is involved; a caseless script contributes nothing because
/// capitalization is not name evidence there.
pub fn script_person_tokens(source_texts: &[&str], language: &str) -> ScriptContext {
    let mut context = ScriptContext::default();
    let mut surnames: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut given_names: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if !semantic_core::lexicon::lexicon()
        .language_profiles
        .is_cased(language)
    {
        return context;
    }
    for text in source_texts {
        let Ok(tokens) = tokenize_untyped(text, language) else {
            continue;
        };
        let mut run: Vec<&Token> = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            let name_like = token.text.chars().next().is_some_and(char::is_uppercase);
            // Generational suffixes are conventionally separated from the
            // surname by a period ("Floyd Mayweather Jr."). That period is
            // sentence punctuation to the generic run splitter, but here it
            // belongs to the name form and must not sever its surname link.
            if is_generational_name_suffix(&token.text)
                && run
                    .iter()
                    .filter(|part| !is_stop_token(part, language))
                    .count()
                    >= 2
            {
                run.push(token);
                continue;
            }
            let particle = !run.is_empty()
                && is_name_particle(&token.text, language)
                && tokens.get(index + 1).is_some_and(|next| {
                    starts_uppercase(&next.text)
                        && !is_stop_token(next, language)
                        && !text.as_bytes()[token.end..next.start]
                            .iter()
                            .any(|byte| is_phrase_breaking_byte(*byte))
                });
            if name_like || particle {
                // A sentence break ends the name: "Garlasco. La mattina" is
                // a place and a new sentence, never the place "Garlasco La".
                if let Some(previous) = run.last() {
                    if text.as_bytes()[previous.end..token.start]
                        .iter()
                        .any(|byte| is_phrase_breaking_byte(*byte))
                    {
                        flush_name_run(
                            &mut run,
                            &mut context,
                            &mut surnames,
                            &mut given_names,
                            language,
                        );
                        if particle {
                            // A particle cannot open a name run.
                            continue;
                        }
                    }
                }
                run.push(token);
                continue;
            }
            flush_name_run(
                &mut run,
                &mut context,
                &mut surnames,
                &mut given_names,
                language,
            );
        }
        flush_name_run(
            &mut run,
            &mut context,
            &mut surnames,
            &mut given_names,
            language,
        );
    }
    // Only a surname that resolves to exactly one full name is an alias; two
    // people sharing it stay two people.
    for (surname, names) in surnames {
        if names.len() == 1 {
            if let Some(name) = names.into_iter().next() {
                // German marks possession on the name itself ("Merkels
                // Amtszeit"), so the genitive form names the same person.
                if semantic_core::lexicon::lexicon()
                    .language_profiles
                    .capitalized_nouns(language)
                {
                    context
                        .person_surnames
                        .insert(format!("{surname}s"), name.clone());
                }
                context.person_surnames.insert(surname, name);
            }
        }
    }
    // The same rule for the leading token: "Ilary" is Ilary Blasi, and
    // "Francesco" is Francesco Totti. A given name shared by two people, a
    // place or a curated institution contributes nothing.
    for (given, names) in given_names {
        if names.len() == 1 {
            if let Some(name) = names.into_iter().next() {
                context.person_given_names.insert(given, name);
            }
        }
    }
    for name in &context.person_names {
        let parts: Vec<&str> = name.split_whitespace().collect();
        for index in 1..parts.len() {
            if is_name_particle(parts[index], language) && index + 1 < parts.len() {
                let alias = parts[index..].join(" ");
                match context.person_aliases.get(&alias) {
                    Some(existing) if existing != name => {}
                    _ => {
                        context.person_aliases.insert(alias, name.clone());
                    }
                }
            }
        }
    }
    // Explicit name statements may contain a public/stage name that the NER
    // model typed as an organization (for example, a two-token artist name).
    // Make those capitalized runs available only to the cue parser below;
    // without an explicit relationship cue they do not become people.
    let mut cue_names = context.person_names.clone();
    cue_names.extend(context.person_name_tokens.iter().cloned());
    for text in source_texts {
        cue_names.extend(capitalized_multiword_runs(text, language));
        if let Ok(tokens) = tokenize_untyped(text, language) {
            cue_names.extend(tokens.into_iter().filter_map(|token| {
                let letters: Vec<char> =
                    token.text.chars().filter(|ch| ch.is_alphabetic()).collect();
                (letters.len() >= 2 && letters.iter().all(|ch| ch.is_uppercase()))
                    .then(|| token.text.to_lowercase())
            }));
        }
    }
    for text in source_texts {
        collect_explicit_person_aliases(text, language, &cue_names, &mut context.person_aliases);
    }
    // Short aliases and alternate forms in an explicit relationship must
    // converge on the same canonical person. Without this step `King Von`
    // could map to `Dayvon Bennett` while a later `Von` stayed a third ID.
    let explicit_aliases = context.person_aliases.clone();
    let mut short_alias_targets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (alias, canonical) in explicit_aliases {
        if alias == canonical {
            continue;
        }
        for name in [&alias, &canonical] {
            if let Some(last) = name.split_whitespace().last() {
                if last.len() >= 2 {
                    short_alias_targets
                        .entry(last.to_string())
                        .or_default()
                        .insert(canonical.clone());
                }
            }
        }
    }
    for (alias, targets) in short_alias_targets {
        if targets.len() == 1 {
            if let Some(canonical) = targets.into_iter().next() {
                context.person_aliases.entry(alias).or_insert(canonical);
            }
        }
    }
    context
}

pub(crate) fn capitalized_multiword_runs(source: &str, language: &str) -> BTreeSet<String> {
    let Ok(tokens) = tokenize_untyped(source, language) else {
        return BTreeSet::new();
    };
    let mut names = BTreeSet::new();
    let mut run: Vec<String> = Vec::new();
    let mut previous_end: Option<usize> = None;
    let flush = |run: &mut Vec<String>, names: &mut BTreeSet<String>| {
        if run.len() >= 2 && !run.iter().any(|token| is_heading_surface(token)) {
            names.insert(run.join(" ").to_lowercase());
        }
        run.clear();
    };
    for token in tokens {
        if previous_end.is_some_and(|end| {
            source
                .get(end..token.start)
                .is_some_and(|gap| gap.bytes().any(super::is_phrase_breaking_byte))
        }) {
            flush(&mut run, &mut names);
        }
        let capitalized = token.text.chars().next().is_some_and(char::is_uppercase);
        if capitalized && !is_stop_token(&token, language) {
            run.push(token.text);
        } else {
            flush(&mut run, &mut names);
        }
        previous_end = Some(token.end);
    }
    flush(&mut run, &mut names);
    names
}

pub(crate) fn collect_explicit_person_aliases(
    source: &str,
    language: &str,
    names: &BTreeSet<String>,
    aliases: &mut BTreeMap<String, String>,
) {
    let Ok(tokens) = tokenize_untyped(source, language) else {
        return;
    };
    let lower: Vec<String> = tokens
        .iter()
        .map(|token| token.text.to_lowercase())
        .collect();
    let cues: &[(&[&str], bool)] = &[
        (&["known", "as"], false),
        (&["also", "known", "as"], false),
        (&["aka"], false),
        (&["called"], false),
        (&["born"], true),
        (&["né"], true),
        (&["née"], true),
        (&["nacido"], true),
        (&["nacida"], true),
        (&["nascido"], true),
        (&["nascida"], true),
        (&["real", "name", "is"], true),
        (&["whose", "real", "name", "is"], true),
        (&["whose", "name", "is"], true),
        (&["cuyo", "nombre", "es"], true),
        (&["cuya", "nombre", "es"], true),
        (&["vero", "nome", "è"], true),
        (&["detto"], false),
        (&["chiamato"], false),
    ];
    for (cue, cue_is_real_name) in cues {
        for index in 0..lower.len().saturating_sub(cue.len().saturating_sub(1)) {
            if !lower
                .get(index..index + cue.len())
                .is_some_and(|part| part.iter().map(String::as_str).eq(cue.iter().copied()))
            {
                continue;
            }
            let before = nearest_name_run(&lower, index, names, true);
            let after = nearest_name_run(&lower, index + cue.len(), names, false);
            let (Some(before), Some(after)) = (before, after) else {
                continue;
            };
            let (alias, canonical) = if *cue_is_real_name {
                (before, after)
            } else {
                (after, before)
            };
            if alias != canonical {
                aliases.insert(alias, canonical.clone());
                // The canonical side of an explicit name statement is also
                // definitive person evidence. This matters when the model
                // labels a short acronym (`RM`) as an organization.
                aliases.insert(canonical.clone(), canonical);
            }
        }
    }
    // German marks possession on the name itself ("Merkels Amtszeit"). The
    // genitive form names the person whose name contains the stem, when the
    // script states exactly one such person.
    for token in &tokens {
        let lower = token.text.to_lowercase();
        let Some(stem) = lower.strip_suffix('s') else {
            continue;
        };
        if stem.len() < 3 || !token.text.chars().next().is_some_and(char::is_uppercase) {
            continue;
        }
        let matches: Vec<&String> = names
            .iter()
            .filter(|name| name.split_whitespace().any(|part| part == stem))
            .collect();
        if matches.len() == 1 {
            aliases.insert(lower.clone(), matches[0].clone());
        }
    }
    // A nickname cue names the token right after it: "The nickname Money became
    // part of Floyd's public persona." The person is the nearest full name in
    // the text, or the only full name of the script.
    for (index, word) in lower.iter().enumerate() {
        if !matches!(
            word.as_str(),
            "nickname"
                | "nicknamed"
                | "soprannome"
                | "soprannominato"
                | "apodo"
                | "apodado"
                | "spitzname"
                | "surnom"
                | "alcunha"
                | "apelido"
        ) {
            continue;
        }
        let Some(alias_token) = tokens.get(index + 1) else {
            continue;
        };
        if !alias_token
            .text
            .chars()
            .next()
            .is_some_and(char::is_uppercase)
        {
            continue;
        }
        let canonical = nearest_name_run(&lower, index + 1, names, true)
            // Descriptive wording can intervene between a name and the
            // explicit nickname cue ("is a boxer also known by the nickname
            // Money"). Keep a modest clause-sized window for that cue.
            .or_else(|| nearest_name_run_within(&lower, index + 1, names, true, 16))
            .or_else(|| nearest_name_run(&lower, index + 1, names, false))
            .or_else(|| {
                let full_names: Vec<&String> = names
                    .iter()
                    .filter(|name| name.split_whitespace().count() >= 2)
                    .collect();
                if full_names.len() == 1 {
                    Some(full_names[0].clone())
                } else {
                    None
                }
            })
            // The same sentence can name the person only in the possessive:
            // "part of Floyd’s public persona".
            .or_else(|| {
                tokens.iter().enumerate().find_map(|(index, token)| {
                    // The tokenizer either keeps "Floyd’s" as one token or
                    // splits it into "Floyd" and the clitic "’s".
                    let clitic = tokens
                        .get(index + 1)
                        .is_some_and(|next| matches!(next.text.as_str(), "’s" | "'s"));
                    let surface = if clitic {
                        token.text.as_str()
                    } else {
                        token
                            .text
                            .strip_suffix("’s")
                            .or_else(|| token.text.strip_suffix("'s"))?
                    };
                    let key = surface.to_lowercase();
                    names
                        .iter()
                        .find(|name| {
                            name.split_whitespace().next() == Some(key.as_str())
                                || name.split_whitespace().last() == Some(key.as_str())
                        })
                        .cloned()
                })
            });
        if let Some(canonical) = canonical {
            let alias = alias_token.text.to_lowercase();
            if alias != canonical {
                aliases.insert(alias, canonical);
            }
        }
    }
}
