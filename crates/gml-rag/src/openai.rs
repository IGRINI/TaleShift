use once_cell::sync::OnceCell;
use std::collections::HashMap;
use std::time::Duration;

use gml_config::rag::{self, OpenAI};
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::{json, Value};

use crate::error::{RagError, Result};
use crate::vector::decode_embedding_value;

pub(super) const ENDPOINT: &str = "https://api.openai.com/v1/embeddings";

fn request(model: &str, batch: &[String], key: &str, timeout: f64) -> Result<RequestBuilder> {
    if !rag::MODELS.contains(&model)
        || batch.is_empty()
        || batch.iter().any(|s| s.trim().is_empty())
    {
        return Err(RagError::Value("Invalid OpenAI embedding input".into()));
    }
    static CLIENT: OnceCell<Client> = OnceCell::new();
    let http = CLIENT.get_or_try_init(|| {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
    })?;
    Ok(http
        .post(ENDPOINT)
        .bearer_auth(key)
        .timeout(Duration::try_from_secs_f64(timeout).unwrap_or(Duration::from_secs(20)))
        .json(&json!({"model":model, "input":batch, "encoding_format":"float"})))
}

pub(super) fn embed(
    api: &OpenAI,
    batch: &[String],
    timeout: f64,
) -> Result<HashMap<i64, Vec<f64>>> {
    let key = rag::key(&api.settings_path)
        .get()
        .ok_or_else(|| RagError::Value("OpenAI RAG API key required".into()))?;
    let count = batch.len();
    let batch = batch.to_vec();
    let model = api.model.clone();
    std::thread::spawn(move || {
        let response = request(&model, &batch, &key, timeout)?.send()?;
        if !response.status().is_success() {
            return Err(RagError::Value(format!(
                "OpenAI embeddings HTTP {}",
                response.status().as_u16()
            )));
        }
        decode(response.json()?, count)
    })
    .join()
    .map_err(|_| RagError::Value("RAG HTTP worker panicked".into()))?
}

fn decode(body: Value, count: usize) -> Result<HashMap<i64, Vec<f64>>> {
    let items = body["data"]
        .as_array()
        .filter(|items| items.len() == count)
        .ok_or(RagError::BadEmbedding)?;
    let mut result = HashMap::new();
    let mut dimensions = None;
    for item in items {
        let index = item["index"]
            .as_u64()
            .filter(|&i| i < count as u64)
            .ok_or(RagError::BadEmbedding)?;
        let vector = decode_embedding_value(&item["embedding"])?;
        if vector.is_empty()
            || !vector.iter().all(|v| v.is_finite())
            || *dimensions.get_or_insert(vector.len()) != vector.len()
            || result.insert(index as i64, vector).is_some()
        {
            return Err(RagError::BadEmbedding);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{resolve_cache_path, with_engine_at, Embedder};
    use gml_config::Config;

    #[test]
    fn openai_request_has_only_embedding_fields_and_is_pinned_to_openai() {
        let model = rag::MODELS[0];
        let req = request(model, &["Ледяное море".into()], "test-key", 5.0)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(req.url().as_str(), "https://api.openai.com/v1/embeddings");
        assert_eq!(req.headers()["authorization"], "Bearer test-key");
        let body: Value = serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(
            body,
            json!({"model":"text-embedding-3-small","input":["Ледяное море"],"encoding_format":"float"})
        );
        assert!(request("chat-model", &["hello".into()], "test-key", 5.0).is_err());
    }

    #[test]
    fn openai_orders_and_normalizes_vectors_and_rejects_bad_batches() {
        let a = json!({"index":1,"embedding":[0.0,2.0]});
        let b = json!({"index":0,"embedding":[3.0,0.0]});
        let rows = decode(json!({"data":[a,b]}), 2).unwrap();
        assert_eq!(rows[&0], [1.0, 0.0]);
        assert_eq!(rows[&1], [0.0, 1.0]);
        for bad in [
            json!([a]),
            json!([a, a]),
            json!([a,{"index":2,"embedding":[1,2]}]),
            json!([a,{"index":0,"embedding":[1]}]),
            json!([a,{"index":0,"embedding":[]}]),
        ] {
            assert!(decode(json!({"data":bad}), 2).is_err());
        }
    }

    #[test]
    fn changing_providers_and_models_preserves_each_world_cache_without_mixing_vectors() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = Config::from_env();
        cfg.rag_worlds_dir = tmp.path().join("worlds").to_string_lossy().into();
        let path = resolve_cache_path(&cfg, Some("A"));
        let text = "The lighthouse".to_owned();
        let select = |cfg: &mut Config, model: Option<&str>| {
            cfg.rag_openai = model.map(|id| OpenAI {
                model: id.into(),
                settings_path: tmp.path().join("settings.json"),
            });
        };
        let variants = [None, Some(rag::MODELS[0]), Some(rag::MODELS[1])];
        for (i, model) in variants.into_iter().enumerate() {
            select(&mut cfg, model);
            with_engine_at(&cfg, &path, |engine| {
                let client = &engine.embedder;
                assert!(client
                    .cache
                    .get_many(&client.model, std::slice::from_ref(&text))?
                    .is_empty());
                client
                    .cache
                    .put_many(&client.model, &[(text.clone(), vec![1.0; i + 1])])
            })
            .unwrap();
        }
        for (i, model) in variants.into_iter().enumerate() {
            select(&mut cfg, model);
            with_engine_at(&cfg, &path, |engine| {
                assert_eq!(
                    engine.embedder.embed(std::slice::from_ref(&text))?[0].len(),
                    i + 1
                );
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(
            crate::purge_embeddings_for_texts(&[text], &cfg, Some("A")),
            3
        );
    }
}
