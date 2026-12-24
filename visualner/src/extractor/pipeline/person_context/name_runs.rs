use super::*;

pub(crate) fn nearest_name_run(
    tokens: &[String],
    boundary: usize,
    names: &BTreeSet<String>,
    before: bool,
) -> Option<String> {
    nearest_name_run_within(tokens, boundary, names, before, 6)
}

pub(crate) fn nearest_name_run_within(
    tokens: &[String],
    boundary: usize,
    names: &BTreeSet<String>,
    before: bool,
    max_gap: usize,
) -> Option<String> {
    let mut matches = Vec::new();
    for name in names {
        let parts: Vec<String> = name.split_whitespace().map(str::to_string).collect();
        if parts.is_empty() {
            continue;
        }
        for start in 0..=tokens.len().saturating_sub(parts.len()) {
            if tokens.get(start..start + parts.len()) != Some(parts.as_slice()) {
                continue;
            }
            let end = start + parts.len();
            let gap = if before {
                boundary.saturating_sub(end)
            } else {
                start.saturating_sub(boundary)
            };
            if gap <= max_gap && ((before && end <= boundary) || (!before && start >= boundary)) {
                matches.push((gap, parts.len(), start, name.clone()));
            }
        }
    }
    matches.sort_by_key(|(gap, length, start, _)| {
        (
            *gap,
            std::cmp::Reverse(*length),
            if before {
                std::cmp::Reverse(*start)
            } else {
                std::cmp::Reverse(usize::MAX - *start)
            },
        )
    });
    matches.first().map(|(_, _, _, name)| name.clone())
}

pub(crate) fn flush_name_run(
    run: &mut Vec<&Token>,
    context: &mut ScriptContext,
    surnames: &mut BTreeMap<String, BTreeSet<String>>,
    given_names: &mut BTreeMap<String, BTreeSet<String>>,
    language: &str,
) {
    // Two *significant* tokens make a name. "Garlasco La" is a place followed
    // by an article, so it must not contribute "garlasco" as a person token.
    let significant = run
        .iter()
        .filter(|token| !is_stop_token(token, language))
        .count();
    let usable = significant >= 2 && !run.iter().any(|token| is_heading_surface(&token.text));
    if usable {
        // A leading known place is a city, not a person token: the run
        // "Пермь Мария Соколова" must not make "пермь" look like a name
        // fragment that can suppress the LOCATION candidate later. The same
        // holds for a curated institution head: "Staatsanwaltschaft Berlin"
        // is a court, not a person name, so seeding its tokens would make
        // "berlin" look like a name fragment and drop the LOCATION candidate
        // the nested-place mechanism just produced.
        let skip_leading_place = run.len() >= 3
            && is_known_place(&run[0].text, language)
            && !is_name_particle(&run[1].text, language);
        let significant_surface = run
            .iter()
            .filter(|token| !is_stop_token(token, language))
            .map(|token| token.text.as_str())
            .collect::<Vec<&str>>()
            .join(" ");
        // A run that names an institution or a facility can end in the place it
        // serves, and that place is a LOCATION of its own: "Staatsanwaltschaft
        // Berlin", "Landgericht München", "Pengadilan Surabaya", "Università
        // di Torino", "Stadio Aurora di Torino". A person run does not: in
        // "Elena Messina" the place-looking token is a surname. The head is the
        // first *substantive* token — the leading function word of "Lo Stadio
        // Aurora di Torino" is not the head, and reading it as one would hide
        // the facility cue and seed the city as a name fragment.
        let head_surface = run
            .iter()
            .find(|token| !is_stop_token(token, language))
            .map(|token| token.text.as_str())
            .unwrap_or("");
        let institution_run = values::institution_cue_kind(&significant_surface, language)
            .is_some()
            || opens_organization_name(head_surface, language);
        let facility_run = values::opens_facility_name(head_surface);
        // Alias evidence is seeded only after the run survives typed-name
        // checks. Otherwise "Trump Tower" contributes a competing pseudo-
        // surname `Trump`, making a later `Trump` ambiguous instead of an
        // alias of Donald Trump.
        if values::curated_typed_entity(&significant_surface).is_some_and(|kind| kind != "PERSON")
            || is_known_place(&significant_surface, language)
            || institution_run
            || facility_run
        {
            run.clear();
            return;
        }
        // German marks possession on the name, and a capitalised noun follows
        // it: "Merkels Amtszeit" is a person plus a common noun, not a name.
        // Seeding it as a name would make "Amtszeit" a person mention.
        let german_possessive = semantic_core::lexicon::lexicon()
            .language_profiles
            .capitalized_nouns(language)
            && run.len() == 2
            && run[1].upos.as_deref() == Some("NOUN")
            && run[0].text.to_lowercase().ends_with('s');
        if german_possessive {
            run.clear();
            return;
        }
        context.person_names.insert(
            run.iter()
                .map(|token| token.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase(),
        );
        // A facility noun also opens ordinary names: "Stadio Aurora" is a
        // facility whose second token is part of its name, not its city, so a
        // facility keeps its trailing place only when the language's genitive
        // marker binds it ("di Torino"). An institution needs no marker: a
        // court or prosecutor's office is *of* the city it names.
        let genitive_markers = &semantic_core::lexicon::lexicon()
            .facility
            .bare_location_prepositions;
        let last_significant = run
            .iter()
            .rposition(|token| !is_stop_token(token, language));
        for (position, token) in run.iter().enumerate().skip(usize::from(skip_leading_place)) {
            if is_stop_token(token, language) {
                continue;
            }
            let follows_genitive = position > 0
                && genitive_markers
                    .iter()
                    .any(|marker| run[position - 1].text.to_lowercase() == *marker);
            let trailing_place = (position == last_significant.unwrap_or(usize::MAX))
                && (institution_run || (facility_run && follows_genitive))
                && is_known_place(&token.text, language);
            if trailing_place {
                continue;
            }
            context.person_name_tokens.insert(token.text.to_lowercase());
        }
        // A surname is only claimed from an unambiguous two-word name that is
        // neither a place nor a curated institution. "Chiara Poggi" yields
        // "poggi"; "Corte d'Assise" and "Hall of Fame" yield nothing.
        let significant_tokens: Vec<&&Token> = run
            .iter()
            .filter(|token| !is_stop_token(token, language))
            .collect();
        // Only a true name contributes a surname alias: two tokens, or three
        // when the middle one is a nobiliary particle ("Stefano De Martino").
        // Counting substantive tokens alone let a sentence-initial common noun
        // plus a particle ("Immagini di Trump") compete with "Donald Trump".
        let particle_name = run.len() == 3
            && significant_tokens.len() == 3
            && is_name_particle(&run[1].text, language);
        let generational_suffix = run.len() == 3
            && significant_tokens.len() == 3
            && is_generational_name_suffix(&run[2].text);
        if (run.len() == 2 || particle_name || generational_suffix)
            && significant_tokens.len() == run.len()
        {
            let first = significant_tokens[0].text.as_str();
            let last = significant_tokens[if particle_name { 2 } else { 1 }]
                .text
                .as_str();
            let surface = run
                .iter()
                .map(|token| token.text.as_str())
                .collect::<Vec<&str>>()
                .join(" ");
            if !is_known_place(first, language)
                && !is_known_place(last, language)
                && values::institution_cue_kind(&surface, language).is_none()
            {
                surnames
                    .entry(last.to_lowercase())
                    .or_default()
                    .insert(surface.clone());
                // The leading token of an unambiguous two-word name is the
                // same person, but only when the tagger calls it a proper
                // noun: German capitalizes every noun, so "Historische
                // Fahrzeuge" must not make "fahrzeuge" a person alias.
                given_names
                    .entry(first.to_lowercase())
                    .or_default()
                    .insert(surface);
            }
        }
    }
    run.clear();
}
