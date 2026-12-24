use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Emotion {
    #[default]
    Neutral,
    Calm,
    Happy,
    Sad,
    Angry,
    Afraid,
    Surprised,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Reaction {
    #[default]
    None,
    Sigh,
    Laughter,
    ConfirmationEn,
    QuestionEn,
    QuestionAh,
    QuestionOh,
    QuestionEi,
    QuestionYi,
    SurpriseAh,
    SurpriseOh,
    SurpriseWa,
    SurpriseYo,
    DissatisfactionHnn,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub speed: f64,
    pub whisper: bool,
    pub emotion: Emotion,
    pub reaction: Reaction,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            speed: 1.0,
            whisper: false,
            emotion: Emotion::Neutral,
            reaction: Reaction::None,
        }
    }
}

impl Style {
    pub fn valid(&self) -> bool {
        (0.65..=1.5).contains(&self.speed)
    }

    pub fn cue(&mut self, delivery: &str) {
        match delivery {
            "whisper" => self.whisper = true,
            "hurried" => self.speed *= 1.10,
            "slow" => self.speed *= 0.90,
            "sigh" => self.reaction = Reaction::Sigh,
            "laughter" => self.reaction = Reaction::Laughter,
            "surprise" => self.reaction = Reaction::SurpriseAh,
            "grumble" => self.reaction = Reaction::DissatisfactionHnn,
            _ => {}
        }
    }

    pub(crate) fn apply(&self, request: &mut Value) {
        let (pace, pitch) = match self.emotion {
            Emotion::Neutral => (1.0, 100),
            Emotion::Calm => (0.92, 99),
            Emotion::Happy => (1.06, 103),
            Emotion::Sad => (0.86, 97),
            Emotion::Angry => (1.12, 98),
            Emotion::Afraid => (1.14, 104),
            Emotion::Surprised => (1.02, 105),
        };
        request["speed"] = json!((self.speed * pace).clamp(0.65, 1.5));
        request["pitch"] = json!(pitch);
        if self.whisper {
            request["instruct"] = json!("whisper");
        }
        if self.reaction != Reaction::None {
            let tag = json!(self.reaction);
            request["reaction"] = json!(format!("[{}]", tag.as_str().unwrap()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressions_compose_without_changing_the_reference() {
        let mut style = Style {
            speed: 1.4,
            emotion: Emotion::Afraid,
            reaction: Reaction::QuestionOh,
            ..Style::default()
        };
        style.cue("whisper");
        let mut request = json!({"profile":"saved", "text":"What?"});
        style.apply(&mut request);
        assert_eq!(request["profile"], "saved");
        assert_eq!(request["text"], "What?");
        assert_eq!(request["instruct"], "whisper");
        assert_eq!(request["reaction"], "[question-oh]");
        assert_eq!(request["speed"], 1.5);
        assert_eq!(request["pitch"], 104);
    }

    #[test]
    fn unsupported_directions_are_not_forwarded_to_the_tokenizer() {
        for value in [
            json!({"reaction":"[scream]"}),
            json!({"emotion":"bad"}),
            json!({"pitch":-1}),
        ] {
            assert!(serde_json::from_value::<Style>(value).is_err());
        }
        assert!(!Style {
            speed: 0.0,
            ..Style::default()
        }
        .valid());
    }
}
