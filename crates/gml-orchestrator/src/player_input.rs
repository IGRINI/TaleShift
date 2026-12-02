pub(crate) fn in_world_text(input: &str) -> String {
    let mut visible = String::new();
    let mut brackets = 0;
    for ch in input.chars() {
        match ch {
            '[' => brackets += 1,
            ']' if brackets > 0 => brackets -= 1,
            _ if brackets == 0 => visible.push(ch),
            _ => {}
        }
    }
    visible.trim().to_owned()
}

pub(crate) struct PlayerInput {
    pub visible: String,
    pub speech: String,
    pub action: String,
}

impl PlayerInput {
    pub fn parse(input: &str) -> Option<Self> {
        let visible = in_world_text(input);
        let mut speech = Vec::new();
        let mut action = Vec::new();
        let mut closing = None;
        let mut start = 0;

        for (index, ch) in visible.char_indices() {
            if closing == Some(ch) {
                speech.push(&visible[start..index]);
                start = index + ch.len_utf8();
                closing = None;
            } else if closing.is_none() {
                let end = match ch {
                    '"' => '"',
                    '«' => '»',
                    '“' => '”',
                    '„' => '“',
                    _ => continue,
                };
                action.push(&visible[start..index]);
                start = index + ch.len_utf8();
                closing = Some(end);
            }
        }
        let tail = if closing.is_some() {
            &mut speech
        } else {
            &mut action
        };
        tail.push(&visible[start..]);
        let join_parts = |parts: Vec<&str>| {
            parts
                .into_iter()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let speech = join_parts(speech);
        let action = join_parts(action);
        if speech.is_empty() && action.is_empty() {
            return None;
        }
        Some(Self {
            visible,
            speech,
            action,
        })
    }
}
