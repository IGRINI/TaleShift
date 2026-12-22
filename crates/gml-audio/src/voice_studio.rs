use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
    time::{sleep_until, timeout, Instant},
};

use crate::{proc, tts};

const ENGINE: &str = "backend/engines/omnivoice_subprocess/main.py";
const IDLE: Duration = Duration::from_secs(600);
const MAX_FRAME: usize = 64 * 1024 * 1024;

#[derive(Deserialize)]
struct RuntimeLocation {
    root: PathBuf,
}

struct Installation {
    project: PathBuf,
    model: PathBuf,
}

fn python(project: &Path) -> PathBuf {
    project.join(if cfg!(windows) {
        ".venv/Scripts/python.exe"
    } else {
        ".venv/bin/python"
    })
}

fn runtime_project(root: &Path) -> Option<PathBuf> {
    [root.join("project"), root.to_path_buf()]
        .into_iter()
        .find(|path| path.is_absolute() && python(path).is_file() && path.join(ENGINE).is_file())
}

fn complete_model(path: &Path) -> bool {
    [
        "config.json",
        "model.safetensors",
        "tokenizer.json",
        "audio_tokenizer/config.json",
        "audio_tokenizer/model.safetensors",
    ]
    .iter()
    .all(|file| path.join(file).is_file())
}

fn cached_model(cache: &Path) -> Option<PathBuf> {
    let repo = cache.join("models--k2-fsa--OmniVoice");
    let snapshots = repo.join("snapshots");
    let preferred = fs::read_to_string(repo.join("refs/main")).unwrap_or_default();
    let mut candidates: Vec<_> = fs::read_dir(snapshots)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| complete_model(p))
        .collect();
    candidates.sort();
    candidates
        .iter()
        .find(|p| p.file_name().and_then(|s| s.to_str()) == Some(preferred.trim()))
        .cloned()
        .or_else(|| candidates.pop())
}

fn path_from_env(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

impl Installation {
    fn discover() -> Option<Self> {
        let local = path_from_env("LOCALAPPDATA");
        let project = if let Some(root) = path_from_env("GM_VOICESTUDIO_RUNTIME") {
            runtime_project(&root)?
        } else {
            let config = path_from_env("APPDATA")?.join("VoiceStudio");
            let location = fs::read(config.join("runtime-location.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<RuntimeLocation>(&bytes).ok());
            location
                .and_then(|loc| runtime_project(&loc.root))
                .or_else(|| runtime_project(&config.join("runtime")))?
        };
        let model = if let Some(model) = path_from_env("GM_VOICESTUDIO_MODEL") {
            (model.is_absolute() && complete_model(&model)).then_some(model)?
        } else {
            let runtime = project.parent()?;
            [
                Some(runtime.join("models")),
                Some(runtime.join("models/hub")),
                local.map(|p| p.join("OmniVoice/hf_cache")),
                path_from_env("HF_HUB_CACHE"),
                path_from_env("HF_HOME").map(|p| p.join("hub")),
                path_from_env("USERPROFILE")
                    .or_else(|| path_from_env("HOME"))
                    .map(|p| p.join(".cache/huggingface/hub")),
            ]
            .into_iter()
            .flatten()
            .filter(|p| p.is_absolute())
            .find_map(|p| cached_model(&p))?
        };
        Some(Self { project, model })
    }
}

struct Worker {
    child: Child,
    _tree: proc::ProcessTree,
    input: ChildStdin,
    output: ChildStdout,
    expires: Instant,
}

impl Worker {
    async fn start(installation: &Installation) -> io::Result<Self> {
        let project = &installation.project;
        let data = tts::cache_dir().join("voicestudio-worker");
        fs::create_dir_all(&data)?;
        let mut cmd = Command::new(python(project));
        cmd.current_dir(project)
            .arg("-u")
            .arg(project.join(ENGINE))
            .env("OMNIVOICE_MODEL", &installation.model)
            .env("OMNIVOICE_DATA_DIR", data.canonicalize()?)
            .env("OMNIVOICE_PRELOAD_TTS_ASR", "0")
            .env("PYTHONPATH", project)
            .env("PYTHONUTF8", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("HF_HUB_OFFLINE", "1")
            .env("TRANSFORMERS_OFFLINE", "1")
            .env("TORCH_COMPILE_DISABLE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        proc::no_window(&mut cmd);
        let mut child = cmd.spawn()?;
        let mut worker = Self {
            _tree: proc::ProcessTree::attach(
                child
                    .id()
                    .ok_or_else(|| io::Error::other("VoiceStudio exited"))?,
            ),
            input: child.stdin.take().expect("piped stdin"),
            output: child.stdout.take().expect("piped stdout"),
            child,
            expires: Instant::now() + IDLE,
        };
        let ready = worker.read_frame().await?;
        if ready["op"] != "ready" || ready["engine"] != "omnivoice-subprocess" {
            return Err(io::Error::other("Unexpected VoiceStudio worker"));
        }
        Ok(worker)
    }

    async fn read_frame(&mut self) -> io::Result<Value> {
        let len = self.output.read_u32().await? as usize;
        if len == 0 || len > MAX_FRAME {
            return Err(io::Error::other("Invalid VoiceStudio frame size"));
        }
        let mut bytes = vec![0; len];
        self.output.read_exact(&mut bytes).await?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    async fn generate(&mut self, request: Value) -> io::Result<Vec<u8>> {
        let bytes = serde_json::to_vec(&request)?;
        self.input.write_u32(bytes.len() as u32).await?;
        self.input.write_all(&bytes).await?;
        self.input.flush().await?;
        loop {
            let frame = self.read_frame().await?;
            match frame["op"].as_str() {
                Some("progress") => continue,
                Some("audio") => return decode_audio(&frame),
                Some("error") => return Err(io::Error::other("VoiceStudio synthesis failed")),
                _ => return Err(io::Error::other("Invalid VoiceStudio response")),
            }
        }
    }
}

fn decode_audio(frame: &Value) -> io::Result<Vec<u8>> {
    let pcm = STANDARD
        .decode(frame["audio_pcm_b64"].as_str().unwrap_or_default())
        .map_err(io::Error::other)?;
    if frame["audio_format"] != "s16le"
        || frame["sample_rate"] != 24000
        || pcm.is_empty()
        || pcm.len() % 2 != 0
        || frame["n_samples"].as_u64() != Some((pcm.len() / 2) as u64)
    {
        return Err(io::Error::other("Invalid VoiceStudio audio"));
    }
    Ok(tts::pcm_to_wav(&pcm, 24000))
}

#[derive(Clone)]
pub struct VoiceStudio {
    installation: Option<Arc<Installation>>,
    worker: Arc<Mutex<Option<Worker>>>,
}

impl Default for VoiceStudio {
    fn default() -> Self {
        Self {
            installation: Installation::discover().map(Arc::new),
            worker: Arc::default(),
        }
    }
}

pub enum Voice<'a> {
    Design(&'a str),
    Reference { wav: &'a Path, transcript: &'a str },
}

impl VoiceStudio {
    pub fn available(&self) -> bool {
        self.installation.is_some()
    }

    pub async fn unload(&self) {
        self.worker.lock().await.take();
    }

    fn expire_when_idle(&self, pid: Option<u32>) {
        let worker = Arc::downgrade(&self.worker);
        tokio::spawn(async move {
            let mut deadline = Instant::now() + IDLE;
            loop {
                sleep_until(deadline).await;
                let Some(slot) = worker.upgrade() else { break };
                let mut guard = slot.lock().await;
                let Some(current) = guard.as_ref() else { break };
                if current.child.id() != pid {
                    break;
                }
                if current.expires <= Instant::now() {
                    guard.take();
                    break;
                }
                deadline = current.expires;
            }
        });
    }

    pub async fn synthesize(
        &self,
        text: &str,
        language: &str,
        seed: u32,
        voice: Voice<'_>,
    ) -> io::Result<Vec<u8>> {
        let installation = self
            .installation
            .as_ref()
            .ok_or_else(|| io::Error::other("VoiceStudio is not installed"))?;
        let mut request = json!({
            "op":"synthesize", "language":language, "text":text, "seed":seed, "num_step":16
        });
        match voice {
            Voice::Design(tags) => request["instruct"] = json!(tags),
            Voice::Reference { wav, transcript } => {
                request["ref_audio"] = json!(wav);
                request["ref_text"] = json!(transcript);
            }
        }
        let mut slot = self.worker.lock().await;
        if let Some(worker) = slot.as_mut() {
            if worker.child.try_wait()?.is_some() {
                slot.take();
            }
        }
        let mut worker = match slot.take() {
            Some(worker) => worker,
            None => {
                let worker =
                    timeout(Duration::from_secs(30), Worker::start(installation)).await??;
                self.expire_when_idle(worker.child.id());
                worker
            }
        };
        let wav = timeout(Duration::from_secs(180), worker.generate(request)).await??;
        worker.expires = Instant::now() + IDLE;
        *slot = Some(worker);
        Ok(wav)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_truncated_audio_before_caching() {
        let mut audio = json!({"audio_pcm_b64":"AAE=", "sample_rate":24000, "audio_format":"s16le", "n_samples":2});
        assert!(decode_audio(&audio).is_err());
        audio["n_samples"] = json!(1);
        assert_eq!(&decode_audio(&audio).unwrap()[44..], &[0, 1]);
    }

    #[test]
    fn picks_a_complete_snapshot_when_main_has_no_tokenizer() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("models--k2-fsa--OmniVoice");
        fs::create_dir_all(repo.join("refs")).unwrap();
        fs::write(repo.join("refs/main"), "partial").unwrap();
        let good = repo.join("snapshots/complete");
        fs::create_dir_all(good.join("audio_tokenizer")).unwrap();
        for path in [
            "config.json",
            "model.safetensors",
            "tokenizer.json",
            "audio_tokenizer/config.json",
            "audio_tokenizer/model.safetensors",
        ] {
            fs::write(good.join(path), "").unwrap();
        }
        fs::create_dir_all(repo.join("snapshots/partial")).unwrap();
        fs::write(repo.join("snapshots/partial/model.safetensors"), "").unwrap();
        assert_eq!(cached_model(tmp.path()), Some(good));
    }
}
