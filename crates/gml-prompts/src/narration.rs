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

pub fn narration_style_instruction(prompt: &str) -> Option<String> {
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return None;
    }
    Some(
        render_prompt(PromptId::NarrationStyle, minijinja::context! { prompt })
            .expect("embedded narration style prompt must render"),
    )
}
