use crate::RagDocument;
use serde_json::Map;

use super::FateState;

impl FateState {
    pub(crate) fn retrieval_documents(&self, reader: &str) -> Vec<RagDocument> {
        let visible = |readers: &std::collections::BTreeSet<String>| {
            reader == "gm" || readers.contains("public") || readers.contains(reader)
        };
        let mut documents: Vec<_> = self
            .facts
            .iter()
            .filter(|(_, fact)| fact.until.is_none() && visible(&fact.readers))
            .map(|(id, fact)| {
                RagDocument::new(
                    format!("fate:fact:{id}"),
                    "fate_fact".into(),
                    fact.text.clone(),
                    "known".into(),
                    "fate".into(),
                    reader.to_string(),
                    vec![fact.subject.clone(), fact.key.clone()],
                    Map::new(),
                )
            })
            .collect();
        documents.extend(
            self.observations
                .iter()
                .enumerate()
                .filter(|(_, note)| reader == "gm" || note.who == reader)
                .map(|(index, note)| {
                    RagDocument::new(
                        format!("fate:observation:{index}"),
                        "fate_observation".into(),
                        note.text.clone(),
                        "unconfirmed".into(),
                        "witness".into(),
                        reader.to_string(),
                        vec![note.who.clone(), note.key.clone()],
                        Map::new(),
                    )
                }),
        );
        documents
    }
}
