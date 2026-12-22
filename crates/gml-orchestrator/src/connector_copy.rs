use std::sync::Arc;

use gml_llm::{Backend, ModelBinding};
use serde_json::Value;

use crate::{ClientFactory, Session};

impl Session {
    pub fn from_payload_for_connector_copy(
        data: &Value,
        client: Arc<dyn Backend>,
        factory: ClientFactory,
        binding: ModelBinding,
    ) -> Result<Self, String> {
        let mut copy = Self::from_payload_bound(data, client, factory, binding)?;
        copy.set_game_speed(Default::default());
        copy.client_session_id = copy.client.session_id();
        copy.client_thread_id = copy.client.thread_id();
        copy.npc_client_state.clear();
        copy.location_generator_client_state = Default::default();
        copy.character_generator_client_state = Default::default();

        for message in copy
            .gm_messages
            .iter_mut()
            .chain(copy.npc_messages.values_mut().flatten())
            .chain(&mut copy.location_generator_messages)
            .chain(&mut copy.character_generator_messages)
            .chain(
                copy.pending
                    .values_mut()
                    .filter_map(|draft| draft.assistant_message.as_mut()),
            )
        {
            if message["role"] == "assistant" {
                if let Some(fields) = message.as_object_mut() {
                    fields.retain(|key, _| {
                        matches!(
                            key.as_str(),
                            "role" | "content" | "name" | "tool_calls" | "function_call"
                        )
                    });
                }
            }
        }
        Ok(copy)
    }
}
