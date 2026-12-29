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
    fn label(&self, suggested: Option<&Value>) -> String {
        if self.viewer {
            return "the viewer".into();
        }
        let noun = self
            .noun
            .or_else(|| suggested?.get(self.token)?.as_str().and_then(noun))
            .unwrap_or("Person");
        match self.portrait {
            Some(slot) => format!("{noun} from <Image {slot}>"),
            None => format!("the {}", noun.to_lowercase()),
        }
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
        let words: Vec<_> = prompt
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
        for (index, person) in self.people.iter().enumerate() {
            let actor = &mut check["cast"][index];
            if person.portrait.is_some() && !words.contains(&person.token) {
                return Err(format!(
                    "Use {} directly in the action or visible details of this participant.",
                    person.token
                ));
            }
            if let Some(name) = actor["name"].as_str() {
                let parts: Vec<_> = name.split_whitespace().collect();
                if !parts.is_empty() && words.windows(parts.len()).any(|s| s == parts) {
                    return Err(format!("Replace the personal name with {}.", person.token));
                }
            }
            let label = person.label(suggested);
            resolved = resolved.replace(person.token, &label);
            actor["render_label"] = json!(label);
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
        let wrong = json!({"ACTOR_A":"woman", "ACTOR_B":"man"});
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
        let sent = render_text(&prompt, &cast, "wide");
        assert!(sent.ends_with("Use <Image 3> for the setting only."));
        assert!(!sent.contains("Figure"));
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
        let people = json!({"ACTOR_A":"woman","ACTOR_B":"person"});
        let (prompt, _) = cast
            .resolve("At dawn ACTOR_A greets ACTOR_B.", Some(&people), &brief)
            .unwrap();
        assert_eq!(prompt, "At dawn the woman greets the person.");
        assert!(!render_text(&prompt, &cast, "medium").contains("Image"));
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
