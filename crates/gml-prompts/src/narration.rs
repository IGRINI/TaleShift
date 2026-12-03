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
    narration_style_instruction(style_prompt).unwrap_or_default()
}

pub fn narration_style_instruction(prompt: &str) -> Option<String> {
    let prompt = prompt.trim();
    (!prompt.is_empty()).then(|| {
        render_prompt(PromptId::NarrationStyle, minijinja::context! { prompt })
            .expect("embedded narration instructions must render")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_selected_style_produces_an_instruction() {
        assert_eq!(narration_style_instruction(""), None);
        assert_eq!(narration_instructions(" \n "), "");
        for (_, prompt) in NARRATION_STYLE_PRESETS
            .into_iter()
            .chain([("custom", "От первого лица.\n\n<<пример>>")])
        {
            let instruction = narration_style_instruction(prompt).unwrap();
            let (_, text) = instruction.split_once("\n\n").unwrap();
            assert_eq!(text, prompt.trim());
        }
    }
}
