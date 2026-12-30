use serde_json::{json, Value};

const TOKENS: [&str; 5] = ["ACTOR_A", "ACTOR_B", "ACTOR_C", "ACTOR_D", "ACTOR_E"];

struct Person {
    token: &'static str,
    noun: Option<&'static str>,
    portrait: Option<usize>,
    viewer: bool,
}

#[derive(Default)]
pub(super) struct Cast {
    people: Vec<Person>,
    pub(super) location: Option<usize>,
}

fn noun(pronouns: &str) -> Option<&'static str> {
    let lower = pronouns.to_lowercase();
    match lower
        .split(|c: char| !c.is_alphabetic())
        .find(|s| !s.is_empty())?
    {
        "m" | "male" | "masculine" | "man" | "he" | "м" | "он" | "муж" | "мужской" | "мужчина" => {
            Some("Man")
        }
        "f" | "female" | "feminine" | "woman" | "she" | "ж" | "она" | "жен" | "женский"
        | "женщина" => Some("Woman"),
        _ => Some("Person"),
    }
}

impl Person {
    fn label(&self, info: &Value, traits: &str) -> String {
        if self.viewer {
            return "the viewer".into();
        }
        let noun = self
            .noun
            .or_else(|| {
                info["noun"]
                    .as_str()
                    .or_else(|| info.as_str())
                    .and_then(noun)
            })
            .unwrap_or("Person");
        let prefix = if traits.is_empty() {
            String::new()
        } else {
            format!("{traits} ")
        };
        match self.portrait {
            Some(slot) => format!("{prefix}{noun} from <Image {slot}>"),
            None => format!("the {prefix}{}", noun.to_lowercase()),
        }
    }

    fn traits<'a>(&self, info: &'a Value, actor: &Value) -> Result<&'a str, String> {
        if self.viewer {
            return Ok("");
        }
        let traits = info["traits"].as_str().map(str::trim);
        let described = ["identity", "look"]
            .iter()
            .any(|key| actor[*key].as_str().is_some_and(|s| !s.trim().is_empty()));
        if traits.is_none() && described {
            return Err(format!("Supply people.{}.traits with this person's visible distinguishing features, or an empty string if none are known or in frame.", self.token));
        }
        let traits = traits.unwrap_or_default();
        if traits.is_empty() {
            return Ok("");
        }
        if traits.len() > 64
            || traits.split_whitespace().count() > 6
            || !traits
                .bytes()
                .all(|c| c.is_ascii_alphabetic() || matches!(c, b'-' | b' ' | b','))
            || !traits.bytes().any(|c| c.is_ascii_alphabetic())
            || traits.to_ascii_lowercase().split([' ', ',', '-']).any(|s| {
                matches!(
                    s,
                    "man" | "woman" | "person" | "viewer" | "actor" | "image" | "figure"
                )
            })
        {
            return Err(format!("Use at most six English words in people.{}.traits. Supply only short physical adjectives without the noun, name or reference.", self.token));
        }
        Ok(traits)
    }

    fn clothing<'a>(&self, info: &'a Value, actor: &Value) -> Result<&'a str, String> {
        let state = actor["outfit"]["state"].as_str();
        let phrase = info["clothing"]
            .as_str()
            .map(|s| s.trim().trim_end_matches('.').trim_end());
        let correction = || {
            format!(
                "State the current garments and coverage in people.{}.clothing. Use a short English phrase after 'is' without names or image references.",
                self.token
            )
        };
        match state {
            Some("naked") => return Ok("completely naked"),
            Some("bare_above_waist") if phrase.is_none_or(str::is_empty) => {
                return Ok("bare above the waist")
            }
            Some("clothed" | "partial") if phrase.is_none_or(str::is_empty) => {
                return Err(correction())
            }
            None if phrase.is_none() && actor["look"].as_str().is_some_and(|s| !s.is_empty()) => {
                return Err(correction())
            }
            _ => {}
        }
        let phrase = phrase.unwrap_or_default();
        let lower = phrase.to_ascii_lowercase();
        if state == Some("bare_above_waist") && !lower.starts_with("bare above the waist") {
            return Err(format!("Start people.{}.clothing with 'bare above the waist' and mention only garments still worn in view.", self.token));
        }
        if matches!(state, Some("clothed" | "partial"))
            && matches!(
                lower.as_str(),
                "naked" | "completely naked" | "fully naked" | "nude" | "fully nude"
            )
        {
            return Err(correction());
        }
        if phrase.len() > 160
            || phrase.split_whitespace().count() > 22
            || (!phrase.is_empty() && !phrase.bytes().any(|c| c.is_ascii_alphabetic()))
            || !phrase
                .bytes()
                .all(|c| c.is_ascii_alphabetic() || matches!(c, b' ' | b'-' | b','))
            || lower.starts_with("is ")
            || lower
                .split([' ', ',', '-'])
                .any(|s| matches!(s, "actor" | "image" | "figure" | "unchanged" | "unknown"))
        {
            return Err(correction());
        }
        Ok(phrase)
    }
}

impl Cast {
    pub(super) fn prepare(brief: &mut Value, loaded: &[&str]) -> Result<Self, &'static str> {
        let actors = brief["cast"].as_array_mut().ok_or("Missing scene cast")?;
        let slot = |subject: &str| loaded.iter().position(|s| *s == subject).map(|n| n + 1);
        let mut cast = Self {
            people: Vec::with_capacity(actors.len()),
            location: slot("location"),
        };
        for (i, actor) in actors.iter_mut().enumerate() {
            let token = *TOKENS.get(i).ok_or("Too many participants")?;
            let figure = actor
                .as_object_mut()
                .and_then(|o| o.remove("figure"))
                .ok_or("Missing scene figure")?;
            let portrait = slot(figure.as_str().ok_or("Invalid scene figure")?);
            let viewer = actor["viewer"] == true;
            let noun = noun(actor["pronouns"].as_str().unwrap_or_default());
            if viewer && portrait.is_some() {
                return Err("Unexpected viewer portrait");
            }
            actor["token"] = json!(token);
            actor["noun"] = json!(noun);
            actor["has_portrait"] = json!(portrait.is_some());
            cast.people.push(Person {
                token,
                noun,
                portrait,
                viewer,
            });
        }
        for slot in 1..=loaded.len() {
            let matches = cast
                .people
                .iter()
                .filter(|p| p.portrait == Some(slot))
                .count();
            if matches + usize::from(cast.location == Some(slot)) != 1 {
                return Err("Ambiguous scene reference order");
            }
        }
        brief["has_location_reference"] = json!(cast.location.is_some());
        Ok(cast)
    }

    pub(super) fn has_portraits(&self) -> bool {
        self.people.iter().any(|p| p.portrait.is_some())
    }

    fn invalid_marker(&self, word: &str, next: Option<&str>) -> bool {
        let lower = word.to_ascii_lowercase();
        if lower.contains("actor_") {
            return !self.people.iter().any(|p| p.token == word);
        }
        let label = lower.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        matches!(label, "image" | "figure" | "actor")
            && (label != lower || next.is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit())))
    }

    pub(super) fn resolve(
        &self,
        prompt: &str,
        suggested: Option<&Value>,
        brief: &Value,
    ) -> Result<(String, Value), String> {
        let mut words: Vec<_> = prompt
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|s| !s.is_empty())
            .collect();
        if prompt.contains(['<', '>'])
            || words
                .iter()
                .enumerate()
                .any(|(i, word)| self.invalid_marker(word, words.get(i + 1).copied()))
            || !self.people.iter().any(|p| words.contains(&p.token))
        {
            return Err("Use only exact cast tokens. Omit raw image numbers, figure labels and unlisted tokens.".into());
        }
        let mut check = brief.clone();
        let mut resolved = prompt.to_owned();
        let mut clothing = String::new();
        for (index, person) in self.people.iter().enumerate() {
            let actor = &mut check["cast"][index];
            if person.portrait.is_some() && !words.contains(&person.token) {
                return Err(format!(
                    "Use {} directly in the action or visible details of this participant.",
                    person.token
                ));
            }
            let info = suggested
                .and_then(|people| people.get(person.token))
                .unwrap_or(&Value::Null);
            let label = person.label(info, "");
            if words.contains(&person.token) {
                let traits = person.traits(info, actor)?;
                if !traits.is_empty() {
                    let first = person.label(info, traits);
                    resolved = resolved.replacen(person.token, &first, 1);
                    actor["first_mention"] = json!(first);
                    words.extend(traits.split([' ', ',', '-']).filter(|s| !s.is_empty()));
                }
                if brief["adult_scene"] == true && !person.viewer {
                    let phrase = person.clothing(info, actor)?;
                    if !phrase.is_empty() {
                        clothing.push_str(&format!(" {label} is {phrase}."));
                        words.extend(phrase.split([' ', ',', '-']).filter(|s| !s.is_empty()));
                    }
                }
            }
            resolved = resolved.replace(person.token, &label);
            actor["render_label"] = json!(label);
        }
        for (index, person) in self.people.iter().enumerate() {
            if let Some(name) = brief["cast"][index]["name"].as_str() {
                let parts: Vec<_> = name.split_whitespace().collect();
                if !parts.is_empty() && words.windows(parts.len()).any(|s| s == parts) {
                    return Err(format!("Replace the personal name with {}.", person.token));
                }
            }
        }
        if !clothing.is_empty() {
            if let Some((end, _)) = resolved.match_indices(['.', '!', '?']).find(|(i, _)| {
                let rest = &resolved[i + 1..];
                rest.is_empty() || rest.starts_with(char::is_whitespace)
            }) {
                resolved.insert_str(end + 1, &clothing);
            } else {
                resolved = format!("{}.{clothing}", resolved.trim_end_matches('.'));
            }
        }
        Ok((resolved, check))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visuals::romance::render_text;

    fn pair() -> Value {
        json!({"cast":[
            {"figure":"Figure 1", "name":"Aron", "pronouns":"M"},
            {"figure":"Figure 2", "name":"Emilia", "pronouns":"F"}
        ]})
    }

    #[test]
    fn actions_and_possessives_bind_to_upload_order_even_when_mentioned_backwards() {
        let mut brief = pair();
        let cast = Cast::prepare(&mut brief, &["Figure 1", "Figure 2", "location"]).unwrap();
        assert!(brief["cast"][0].get("figure").is_none());
        assert_eq!(brief["cast"][0]["token"], "ACTOR_A");
        assert_eq!(brief["cast"][1]["noun"], "Woman");
        let wrong = json!({"ACTOR_A":{"noun":"woman"}, "ACTOR_B":{"noun":"man"}});
        let (prompt, check) = cast
            .resolve(
                "ACTOR_B takes ACTOR_A's hand. ACTOR_B smiles.",
                Some(&wrong),
                &brief,
            )
            .unwrap();
        assert_eq!(
            prompt,
            "Woman from <Image 2> takes Man from <Image 1>'s hand. Woman from <Image 2> smiles."
        );
        assert_eq!(check["cast"][0]["render_label"], "Man from <Image 1>");
        assert_eq!(check["cast"][1]["render_label"], "Woman from <Image 2>");
        let sent = render_text(&prompt, &cast, &brief);
        assert!(sent.ends_with("Use <Image 3> for the setting only."));
        assert!(!sent.contains("Figure"));
    }

    #[test]
    fn short_features_follow_the_first_mention_of_their_owner_only() {
        let mut brief = pair();
        brief["cast"][0]["identity"] = json!("Длинные светлые волосы");
        brief["cast"][1]["identity"] = json!("Тёмная кожа, короткие чёрные волосы, рога");
        let cast = Cast::prepare(&mut brief, &["Figure 2", "Figure 1"]).unwrap();
        let people = json!({
            "ACTOR_B":{"noun":"woman","traits":"short-haired, dark-skinned, horned"},
            "ACTOR_A":{"noun":"man","traits":"long-haired blond"}
        });
        let (prompt, check) = cast
            .resolve(
                "At sunset ACTOR_B takes ACTOR_A's hand. ACTOR_A turns to ACTOR_B.",
                Some(&people),
                &brief,
            )
            .unwrap();
        assert_eq!(prompt, "At sunset short-haired, dark-skinned, horned Woman from <Image 1> takes long-haired blond Man from <Image 2>'s hand. Man from <Image 2> turns to Woman from <Image 1>.");
        assert_eq!(
            check["cast"][0]["first_mention"],
            "long-haired blond Man from <Image 2>"
        );
        assert_eq!(check["cast"][0]["render_label"], "Man from <Image 2>");
        assert!(brief["cast"][0].get("first_mention").is_none());
    }

    #[test]
    fn features_never_add_an_unseen_viewer_or_a_phantom_reference() {
        let mut brief = pair();
        brief["cast"][0]["viewer"] = json!(true);
        brief["cast"][1]["look"] = json!("Short hair, horns and a blue jacket");
        let cast = Cast::prepare(&mut brief, &[]).unwrap();
        let people = json!({
            "ACTOR_A":{"traits":"long-haired blond"},
            "ACTOR_B":{"traits":"short-haired horned"}
        });
        let (prompt, _) = cast
            .resolve(
                "At dusk ACTOR_B takes ACTOR_A's hand.",
                Some(&people),
                &brief,
            )
            .unwrap();
        assert_eq!(
            prompt,
            "At dusk the short-haired horned woman takes the viewer's hand."
        );
    }

    #[test]
    fn descriptors_cannot_smuggle_names_references_or_long_descriptions() {
        let mut brief = pair();
        brief["cast"][0]["identity"] = json!("Blond hair");
        let cast = Cast::prepare(&mut brief, &["Figure 1", "Figure 2"]).unwrap();
        let prompt = "ACTOR_A smiles at ACTOR_B.";
        assert!(cast.resolve(prompt, None, &brief).is_err());
        for bad in [
            "Emilia",
            "ACTOR_B",
            "man from <Image 2>",
            "Figure 1",
            "blond man",
            "tall with extremely long shiny golden blond hair",
        ] {
            let people = json!({"ACTOR_A":{"traits":bad}});
            assert!(
                cast.resolve(prompt, Some(&people), &brief).is_err(),
                "{bad}"
            );
        }
        let cropped = json!({"ACTOR_A":{"traits":""}});
        let (detail, _) = cast
            .resolve("ACTOR_A's hand meets ACTOR_B's.", Some(&cropped), &brief)
            .unwrap();
        assert_eq!(
            detail,
            "Man from <Image 1>'s hand meets Woman from <Image 2>'s."
        );
    }

    #[test]
    fn explicit_dress_follows_each_uploaded_portrait_once_after_the_action() {
        let mut brief = pair();
        brief["adult_scene"] = json!(true);
        brief["cast"][0]["outfit"] = json!({"state":"naked"});
        brief["cast"][1]["outfit"] = json!({"state":"bare_above_waist","details":"Black trousers"});
        let cast = Cast::prepare(&mut brief, &["Figure 2", "Figure 1"]).unwrap();
        let people = json!({
            "ACTOR_A":{"traits":"long-haired blond","clothing":"wearing a suit"},
            "ACTOR_B":{"traits":"short-haired","clothing":"bare above the waist in black trousers"}
        });
        let (prompt, _) = cast
            .resolve(
                "ACTOR_B takes ACTOR_A's hand. ACTOR_A smiles.",
                Some(&people),
                &brief,
            )
            .unwrap();
        assert_eq!(prompt, "short-haired Woman from <Image 1> takes long-haired blond Man from <Image 2>'s hand. Man from <Image 2> is completely naked. Woman from <Image 1> is bare above the waist in black trousers. Man from <Image 2> smiles.");
        let (fallback, _) = cast
            .resolve("ACTOR_A faces ACTOR_B.", None, &brief)
            .unwrap();
        assert!(fallback.contains("Man from <Image 2> is completely naked."));
        assert!(fallback.contains("Woman from <Image 1> is bare above the waist."));
        let wrong = json!({"ACTOR_B":{"clothing":"wearing a red shirt"}});
        assert!(cast
            .resolve("ACTOR_A faces ACTOR_B.", Some(&wrong), &brief)
            .is_err());
    }

    #[test]
    fn known_outfits_require_current_details_and_reject_names_and_unbound_references() {
        for state in ["clothed", "partial"] {
            let mut brief = pair();
            brief["adult_scene"] = json!(true);
            brief["cast"][1]["outfit"] =
                json!({"state":state,"details":"Blue shirt with open collar"});
            let cast = Cast::prepare(&mut brief, &["Figure 2"]).unwrap();
            for invalid in [
                "",
                "...",
                "completely naked",
                "unchanged",
                "wearing Emilia's shirt",
                "wearing Aron's coat",
                "like <Image 2>",
                "same as ACTOR_A",
            ] {
                let people = json!({"ACTOR_B":{"clothing":invalid}});
                assert!(cast
                    .resolve("ACTOR_B waves.", Some(&people), &brief)
                    .is_err());
            }
            let people =
                json!({"ACTOR_B":{"clothing":"wearing a blue shirt with the collar open"}});
            let (text, _) = cast
                .resolve("ACTOR_B waves.", Some(&people), &brief)
                .unwrap();
            assert!(text
                .ends_with("Woman from <Image 1> is wearing a blue shirt with the collar open."));
        }
    }

    #[test]
    fn dress_respects_the_viewer_crop_and_safe_rating_on_a_redraw() {
        let mut brief = pair();
        brief["cast"][0]["viewer"] = json!(true);
        brief["cast"][0]["outfit"] = json!({"state":"naked"});
        brief["cast"][1]["look"] = json!("Blue jacket");
        let cast = Cast::prepare(&mut brief, &["Figure 2"]).unwrap();
        let people = json!({"ACTOR_B":{"traits":"","clothing":"wearing a blue jacket"}});
        brief["adult_scene"] = json!(true);
        let (prompt, _) = cast
            .resolve("ACTOR_B holds ACTOR_A's hand.", Some(&people), &brief)
            .unwrap();
        assert_eq!(prompt, "Woman from <Image 1> holds the viewer's hand. Woman from <Image 1> is wearing a blue jacket.");
        brief["adult_scene"] = json!(false);
        brief["cast"][1]["outfit"] = json!({"state":"naked"});
        let unsafe_people = json!({"ACTOR_B":{"traits":"","clothing":"completely naked"}});
        let (safe, _) = cast
            .resolve("ACTOR_B waves.", Some(&unsafe_people), &brief)
            .unwrap();
        assert_eq!(safe, "Woman from <Image 1> waves.");
    }

    #[test]
    fn a_viewer_or_missing_portrait_does_not_consume_an_image_slot() {
        for (viewer, label) in [(true, "the viewer"), (false, "the man")] {
            let mut brief = pair();
            brief["cast"][0]["viewer"] = json!(viewer);
            let cast = Cast::prepare(&mut brief, &["Figure 2"]).unwrap();
            assert_eq!(brief["cast"][0]["has_portrait"], false);
            assert_eq!(brief["cast"][1]["has_portrait"], true);
            let (prompt, _) = cast
                .resolve("ACTOR_B reaches for ACTOR_A's hand.", None, &brief)
                .unwrap();
            assert_eq!(
                prompt,
                format!("Woman from <Image 1> reaches for {label}'s hand.")
            );
        }
    }

    #[test]
    fn legacy_shots_use_scene_nouns_without_reading_current_cards_or_inventing_images() {
        let mut brief = pair();
        brief["cast"][0].as_object_mut().unwrap().remove("pronouns");
        brief["cast"][1]["pronouns"] = Value::Null;
        let cast = Cast::prepare(&mut brief, &[]).unwrap();
        let people = json!({"ACTOR_A":"woman","ACTOR_B":{"noun":"person"}});
        let (prompt, _) = cast
            .resolve("At dawn ACTOR_A greets ACTOR_B.", Some(&people), &brief)
            .unwrap();
        assert_eq!(prompt, "At dawn the woman greets the person.");
        assert!(!render_text(&prompt, &cast, &brief).contains("Image"));
    }

    #[test]
    fn five_similar_subjects_keep_their_own_slots_in_a_reordered_upload() {
        let mut brief = json!({"cast":(1..=5).map(|i| json!({
            "figure":format!("Figure {i}"), "pronouns":"она/её"
        })).collect::<Vec<_>>()});
        let cast = Cast::prepare(
            &mut brief,
            &["Figure 4", "Figure 2", "Figure 1", "Figure 5", "Figure 3"],
        )
        .unwrap();
        let (prompt, _) = cast
            .resolve(
                "ACTOR_A, ACTOR_B and ACTOR_C wave at ACTOR_D and ACTOR_E.",
                None,
                &brief,
            )
            .unwrap();
        assert_eq!(prompt, "Woman from <Image 3>, Woman from <Image 2> and Woman from <Image 5> wave at Woman from <Image 1> and Woman from <Image 4>.");
    }

    #[test]
    fn invalid_cast_markers_and_unbound_portraits_require_a_rewrite() {
        let mut brief = pair();
        let cast = Cast::prepare(&mut brief, &["Figure 1", "Figure 2"]).unwrap();
        for invalid in [
            "Aron and Emilia walk together.",
            "ACTOR_A holds Emilia's hand while ACTOR_B smiles.",
            "ACTOR_B smiles.",
            "ACTOR_A and ACTOR_B in <Image 2>.",
            "ACTOR_A, ACTOR_B, Figure 1.",
            "Image2: ACTOR_A meets ACTOR_B.",
            "ACTOR_A and ACTOR_B wave to ACTOR_C.",
            "ACTOR_A and ACTOR_B wave to xACTOR_A.",
        ] {
            assert!(cast.resolve(invalid, None, &brief).is_err(), "{invalid}");
        }
        assert!(Cast::prepare(&mut pair(), &["Figure 2", "Figure 2"]).is_err());
        assert!(Cast::prepare(&mut pair(), &["Figure 3"]).is_err());
    }
}
