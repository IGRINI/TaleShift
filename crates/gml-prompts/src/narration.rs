use crate::{render_prompt, PromptId};

pub const NARRATION_STYLE_PRESETS: [(&str, &str); 2] = [
    (
        "conversational",
        include_str!("../prompts/narration/conversational.prompt.md"),
    ),
    (
        "atmospheric",
        include_str!("../prompts/narration/atmospheric.prompt.md"),
    ),
];

pub fn narration_instructions(style_prompt: &str) -> String {
    render_prompt(
        PromptId::NarrationStyle,
        minijinja::context! { prompt => style_prompt.trim() },
    )
    .expect("embedded narration instructions must render")
}

pub fn narration_style_instruction(prompt: &str) -> Option<String> {
    (!prompt.trim().is_empty()).then(|| narration_instructions(prompt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_rules_apply_even_when_scene_style_is_unset() {
        let base = narration_instructions("");
        for rule in ["card fields", "X, not Y", "invented drawbacks"] {
            assert!(base.contains(rule), "missing {rule}");
        }
        assert_eq!(narration_instructions(" \n "), base);
        assert_eq!(narration_style_instruction(""), None);
        for (_, preset) in NARRATION_STYLE_PRESETS {
            let instructions = narration_style_instruction(preset).unwrap();
            let overlay = instructions.strip_prefix(&base).unwrap();
            assert!(overlay.contains("style for scenes"));
            assert!(overlay.ends_with(preset.trim()));
        }
    }
}
