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

#[derive(Clone, PartialEq, Eq)]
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
    fn discover(runtime: &str) -> Option<Self> {
        let local = path_from_env("LOCALAPPDATA");
        let project = if !runtime.trim().is_empty() {
            let root = Path::new(runtime.trim());
            if !root.is_absolute() || runtime.trim().replace('\\', "/").starts_with("//") {
                return None;
            }
            runtime_project(root)?
        } else if let Some(root) = path_from_env("GM_VOICESTUDIO_RUNTIME") {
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

fn interpreter(project: &Path, fallback: bool) -> Command {
    let venv = python(project);
    if cfg!(windows) && !fallback {
        if let Ok(config) = fs::read_to_string(project.join(".venv/pyvenv.cfg")) {
            if let Some(home) = config
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once('=')?;
                    (name.trim() == "home").then(|| PathBuf::from(value.trim()).join("python.exe"))
                })
                .filter(|path| path.is_absolute() && path.is_file())
            {
                let mut cmd = Command::new(home);
                cmd.env("__PYVENV_LAUNCHER__", venv);
                return cmd;
            }
        }
    }
    let mut cmd = Command::new(venv);
    cmd.env_remove("__PYVENV_LAUNCHER__");
    cmd
}

struct Worker {
    installation: Installation,
    child: Child,
    _tree: proc::ProcessTree,
    input: ChildStdin,
    output: ChildStdout,
    expires: Instant,
}

impl Worker {
    async fn start(installation: &Installation, fallback: bool) -> io::Result<Self> {
        let project = &installation.project;
        let data = tts::cache_dir().join("voicestudio-worker");
        fs::create_dir_all(&data)?;
        let mut cmd = interpreter(project, fallback);
        cmd.current_dir(project)
            .args(["-s", "-u"])
            .env_remove("PYTHONHOME")
            .env_remove("PYTHONEXECUTABLE")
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
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        proc::no_window(&mut cmd);
        let mut child = cmd.spawn()?;
        let mut stderr = child.stderr.take().expect("piped stderr");
        tokio::spawn(async move {
            let mut chunk = [0; 4096];
            while let Ok(n @ 1..) = stderr.read(&mut chunk).await {
                let text = String::from_utf8_lossy(&chunk[..n]);
                for marker in [
                    "Fatal Python error",
                    "No Python at",
                    "Unable to create process",
                    "ModuleNotFoundError",
                    "PermissionError",
                    "ImportError",
                    "DLL load failed",
                ] {
                    if text.contains(marker) {
                        tracing::warn!(marker, "VoiceStudio interpreter error");
                    }
                }
            }
        });
        let mut worker = Self {
            installation: installation.clone(),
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
        let ready = worker
            .read_frame()
            .await
            .map_err(|e| io::Error::new(e.kind(), format!("VoiceStudio startup: {e}")))?;
        if ready["op"] != "ready" || ready["engine"] != "omnivoice-subprocess" {
            return Err(io::Error::other("Unexpected VoiceStudio worker"));
        }
        Ok(worker)
    }

    async fn read_frame(&mut self) -> io::Result<Value> {
        let len = match self.output.read_u32().await {
            Ok(len) => len as usize,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                let code = timeout(Duration::from_secs(1), self.child.wait())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .and_then(|s| s.code());
                return Err(io::Error::new(
                    e.kind(),
                    format!("VoiceStudio worker disconnected (exit {code:?})"),
                ));
            }
            Err(e) => return Err(e),
        };
        if len == 0 || len > MAX_FRAME {
            return Err(io::Error::other("Invalid VoiceStudio frame size"));
        }
        let mut bytes = vec![0; len];
        self.output.read_exact(&mut bytes).await?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    async fn generate(&mut self, request: &Value) -> io::Result<Vec<u8>> {
        let bytes = serde_json::to_vec(request)?;
        self.input.write_u32(bytes.len() as u32).await?;
        self.input.write_all(&bytes).await?;
        self.input.flush().await?;
        loop {
            let frame = self.read_frame().await?;
            match frame["op"].as_str() {
                Some("progress") => continue,
                Some("audio") => return decode_audio(&frame),
                Some("error") => {
                    let category = frame["message"]
                        .as_str()
                        .unwrap_or_default()
                        .split(':')
                        .next()
                        .unwrap_or_default();
                    let category = if category.len() <= 60
                        && category
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '.')
                    {
                        category
                    } else {
                        "unknown"
                    };
                    return Err(io::Error::other(format!(
                        "VoiceStudio synthesis failed ({category})"
                    )));
                }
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

#[derive(Default)]
struct Slot {
    worker: Option<Worker>,
    failed: Option<Instant>,
}

impl Slot {
    fn check(&mut self) {
        if self
            .worker
            .as_mut()
            .is_some_and(|w| !matches!(w.child.try_wait(), Ok(None)))
        {
            self.worker.take();
        }
    }
}

#[derive(Clone, Default)]
pub struct VoiceStudio {
    worker: Arc<Mutex<Slot>>,
}

pub enum Voice<'a> {
    Design(&'a str),
    Reference { wav: &'a Path, transcript: &'a str },
}

impl VoiceStudio {
    pub fn project(runtime: &str) -> Option<PathBuf> {
        Installation::discover(runtime).map(|i| i.project)
    }

    pub fn status(&self) -> &'static str {
        let Ok(mut slot) = self.worker.try_lock() else {
            return "busy";
        };
        slot.check();
        if slot.worker.is_some() {
            "ready"
        } else if slot.failed.is_some() {
            "failed"
        } else {
            "idle"
        }
    }

    pub async fn unload(&self) {
        *self.worker.lock().await = Slot::default();
    }

    fn expire_when_idle(&self, pid: Option<u32>) {
        let worker = Arc::downgrade(&self.worker);
        tokio::spawn(async move {
            let mut deadline = Instant::now() + IDLE;
            loop {
                sleep_until(deadline).await;
                let Some(slot) = worker.upgrade() else { break };
                let mut guard = slot.lock().await;
                let Some(current) = guard.worker.as_ref() else {
                    break;
                };
                if current.child.id() != pid {
                    break;
                }
                if current.expires <= Instant::now() {
                    guard.worker.take();
                    break;
                }
                deadline = current.expires;
            }
        });
    }

    pub async fn synthesize(
        &self,
        runtime: &str,
        text: &str,
        language: &str,
        seed: u32,
        voice: Voice<'_>,
        probe: bool,
    ) -> io::Result<Vec<u8>> {
        let installation = Installation::discover(runtime)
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
        slot.check();
        if !probe
            && slot
                .failed
                .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return Err(io::Error::other("VoiceStudio is recovering"));
        }
        let mut current = slot
            .worker
            .take()
            .filter(|w| w.installation == installation);
        for attempt in 0..=1 {
            let result = async {
                let mut worker = match current.take() {
                    Some(worker) => worker,
                    None => {
                        let worker = timeout(
                            Duration::from_secs(30),
                            Worker::start(&installation, attempt != 0),
                        )
                        .await??;
                        self.expire_when_idle(worker.child.id());
                        worker
                    }
                };
                let wav = timeout(Duration::from_secs(180), worker.generate(&request)).await??;
                worker.expires = Instant::now() + IDLE;
                slot.worker = Some(worker);
                slot.failed = None;
                Ok::<_, io::Error>(wav)
            }
            .await;
            match result {
                Err(error)
                    if attempt == 0
                        && matches!(
                            error.kind(),
                            io::ErrorKind::BrokenPipe
                                | io::ErrorKind::UnexpectedEof
                                | io::ErrorKind::ConnectionReset
                                | io::ErrorKind::ConnectionAborted
                                | io::ErrorKind::NotFound
                                | io::ErrorKind::PermissionDenied
                                | io::ErrorKind::TimedOut
                        ) =>
                {
                    tracing::warn!(%error, "Restarting disconnected VoiceStudio worker");
                }
                Err(error) => {
                    slot.failed = Some(Instant::now());
                    return Err(error);
                }
                Ok(wav) => return Ok(wav),
            }
        }
        unreachable!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_runtime_root_and_project_but_not_an_incomplete_installation() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        fs::create_dir_all(python(&project).parent().unwrap()).unwrap();
        fs::write(python(&project), "").unwrap();
        assert!(runtime_project(tmp.path()).is_none());
        fs::create_dir_all(project.join(ENGINE).parent().unwrap()).unwrap();
        fs::write(project.join(ENGINE), "").unwrap();
        assert_eq!(runtime_project(tmp.path()), Some(project.clone()));
        assert_eq!(runtime_project(&project), Some(project.clone()));
    }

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
