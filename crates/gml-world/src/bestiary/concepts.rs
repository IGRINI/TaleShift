use std::collections::BTreeSet;

pub fn same_species_concept(left: &str, right: &str) -> bool {
    let tokens = |text: &str| {
        text.split(|c: char| !c.is_alphabetic())
            .filter(|s| s.chars().count() > 2)
            .take(120)
            .map(str::to_lowercase)
            .filter(|word| {
                !matches!(
                    word.as_str(),
                    "and"
                        | "the"
                        | "with"
                        | "its"
                        | "for"
                        | "from"
                        | "this"
                        | "его"
                        | "как"
                        | "для"
                        | "при"
                        | "или"
                        | "своей"
                        | "это"
                )
            })
            .collect::<BTreeSet<_>>()
    };
    let left = tokens(left);
    let right = tokens(right);
    if left.is_empty() || right.is_empty() {
        return false;
    }
    if left == right {
        return true;
    }
    let common = left.intersection(&right).count();
    common >= 5 && common * 5 >= (left.len() + right.len() - common) * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_relabelled_descriptions_and_allows_distinct_mire_animals() {
        assert!(same_species_concept(
            "Серебряный зверь сбрасывает рога и зовёт стадо через камыши.",
            "Болотный серебряный зверь зовёт стадо через камыши и сбрасывает рога!"
        ));
        assert!(same_species_concept("Glass-winged fox", "GLASS winged FOX"));
        assert!(!same_species_concept(
            "Translucent ray floats above frozen lakes and shields its brood.",
            "Translucent eel waits under the frozen lakes to ambush sprats."
        ));
    }
}
