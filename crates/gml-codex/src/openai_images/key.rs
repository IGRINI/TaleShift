use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::RwLock,
};

use gml_llm::{image_api::KeySource, ConnectorError};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct StoredKey {
    api_key: String,
}

pub(super) struct ApiKey {
    path: PathBuf,
    environment: Option<String>,
    stored: RwLock<Option<StoredKey>>,
}

impl ApiKey {
    pub(super) fn new(path: PathBuf, environment: Option<String>) -> Self {
        let environment = environment
            .map(|key| key.trim().to_owned())
            .filter(|key| !key.is_empty());
        let stored = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<StoredKey>(&bytes).ok())
            .filter(|value| valid(&value.api_key));
        Self {
            path,
            environment,
            stored: RwLock::new(stored),
        }
    }

    pub(super) fn source(&self) -> KeySource {
        if self.environment.is_some() {
            KeySource::Environment
        } else if self.stored.read().expect("image key lock").is_some() {
            KeySource::File
        } else {
            KeySource::Missing
        }
    }

    pub(super) fn get(&self) -> Option<String> {
        self.environment.clone().or_else(|| {
            self.stored
                .read()
                .expect("image key lock")
                .as_ref()
                .map(|k| k.api_key.clone())
        })
    }

    pub(super) fn set(&self, key: Option<&str>) -> Result<(), ConnectorError> {
        if self.environment.is_some() {
            return Err(ConnectorError::operation(
                super::id(),
                "OPENAI_API_KEY is set",
            ));
        }
        let key = key.map(str::trim);
        if key.is_some_and(|key| !valid(key)) {
            return Err(ConnectorError::operation(
                super::id(),
                "Invalid API key format",
            ));
        }
        let mut stored = self.stored.write().expect("image key lock");
        let next = key.map(|key| StoredKey {
            api_key: key.to_owned(),
        });
        self.persist(next.as_ref()).map_err(|_| {
            ConnectorError::operation(super::id(), "Cannot update the image API key")
        })?;
        *stored = next;
        Ok(())
    }

    fn persist(&self, key: Option<&StoredKey>) -> io::Result<()> {
        let Some(key) = key else {
            return match fs::remove_file(&self.path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                result => result,
            };
        };
        let dir = self.path.parent().expect("image connector directory");
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut tmp, key)?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(&self.path)?;
        Ok(())
    }
}

fn valid(key: &str) -> bool {
    !key.is_empty() && key.len() <= 4096 && key.bytes().all(|b| b.is_ascii_graphic())
}
