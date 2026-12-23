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
    sync::{watch, Mutex},
    time::{sleep_until, timeout, Instant},
};

use crate::{proc, tts};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Model {
    #[default]
    OmniVoice,
    VoxCpm2,
}

impl Model {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "omnivoice" => Some(Self::OmniVoice),
            "voxcpm2" => Some(Self::VoxCpm2),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::OmniVoice => "omnivoice",
            Self::VoxCpm2 => "voxcpm2",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::OmniVoice => "OmniVoice",
            Self::VoxCpm2 => "VoxCPM2",
        }
    }

    fn script(self) -> &'static str {
        match self {
            Self::OmniVoice => "backend/engines/omnivoice_subprocess/main.py",
            Self::VoxCpm2 => "backend/engines/voxcpm2_subprocess/main.py",
        }
    }

    fn engine(self) -> &'static str {
        match self {
            Self::OmniVoice => "omnivoice-subprocess",
            Self::VoxCpm2 => "voxcpm2",
        }
    }

    fn rate(self) -> u32 {
        match self {
            Self::OmniVoice => 24000,
            Self::VoxCpm2 => 48000,
        }
    }

    pub fn project(self, runtime: &str) -> Option<PathBuf> {
        Installation::discover(runtime, self).map(|i| i.project)
    }
}

#[derive(Clone, Copy)]
pub struct Target<'a> {
    pub runtime: &'a str,
    pub model: Model,
}

const IDLE: Duration = Duration::from_secs(600);
const MAX_FRAME: usize = 64 * 1024 * 1024;

#[derive(Deserialize)]
struct RuntimeLocation {
    root: PathBuf,
}

#[derive(Clone, PartialEq, Eq)]
struct Installation {
    project: PathBuf,
    model: Model,
    weights: PathBuf,
    environment: PathBuf,
}

fn python(project: &Path) -> PathBuf {
    project.join(if cfg!(windows) {
        ".venv/Scripts/python.exe"
    } else {
        ".venv/bin/python"
    })
}

fn runtime_project(root: &Path, model: Model) -> Option<PathBuf> {
    [root.join("project"), root.to_path_buf()]
        .into_iter()
        .find(|path| {
            path.is_absolute() && python(path).is_file() && path.join(model.script()).is_file()
        })
}

fn complete_model(path: &Path, model: Model) -> bool {
    if model == Model::VoxCpm2 {
        let has = |name| path.join(name).is_file();
        return has("config.json")
            && (has("tokenizer.json") || has("tokenizer.model"))
            && (has("model.safetensors") || has("pytorch_model.bin"))
            && (has("audiovae.safetensors") || has("audiovae.pth"));
    }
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

fn cached_model(cache: &Path, model: Model) -> Option<PathBuf> {
    let repo = cache.join(match model {
        Model::OmniVoice => "models--k2-fsa--OmniVoice",
        Model::VoxCpm2 => "models--openbmb--VoxCPM2",
    });
    let snapshots = repo.join("snapshots");
    let preferred = fs::read_to_string(repo.join("refs/main")).unwrap_or_default();
    let mut candidates: Vec<_> = fs::read_dir(snapshots)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| complete_model(p, model))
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
    fn discover(runtime: &str, model: Model) -> Option<Self> {
        let local = path_from_env("LOCALAPPDATA");
        let project = if !runtime.trim().is_empty() {
            let root = Path::new(runtime.trim());
            if !root.is_absolute() || runtime.trim().replace('\\', "/").starts_with("//") {
                return None;
            }
            runtime_project(root, model)?
        } else if let Some(root) = path_from_env("GM_VOICESTUDIO_RUNTIME") {
            runtime_project(&root, model)?
        } else {
            let config = path_from_env("APPDATA")?.join("VoiceStudio");
            let location = fs::read(config.join("runtime-location.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<RuntimeLocation>(&bytes).ok());
            location
                .and_then(|loc| runtime_project(&loc.root, model))
                .or_else(|| runtime_project(&config.join("runtime"), model))?
        };
        let runtime = project.parent()?;
        let environment = match model {
            Model::OmniVoice => project.clone(),
            Model::VoxCpm2 => {
                let env = path_from_env("OMNIVOICE_VOXCPM2_DIR")
                    .unwrap_or_else(|| runtime.join("data/engines/voxcpm2/voxcpm2"));
                if env.is_absolute()
                    && python(&env).is_file()
                    && env.join(".voicestudio_install_complete").is_file()
                {
                    env
                } else if project
                    .join(".venv/Lib/site-packages/voxcpm/__init__.py")
                    .is_file()
                    || fs::read_dir(project.join(".venv/lib"))
                        .into_iter()
                        .flatten()
                        .flatten()
                        .any(|p| p.path().join("site-packages/voxcpm/__init__.py").is_file())
                {
                    project.clone()
                } else {
                    return None;
                }
            }
        };
        let override_path = match model {
            Model::OmniVoice => "GM_VOICESTUDIO_MODEL",
            Model::VoxCpm2 => "GM_VOICESTUDIO_VOXCPM2_MODEL",
        };
        let weights = if let Some(path) = path_from_env(override_path) {
            (path.is_absolute() && complete_model(&path, model)).then_some(path)?
        } else {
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
            .find_map(|p| cached_model(&p, model))?
        };
        Some(Self {
            project,
            model,
            environment,
            weights,
        })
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
    tree: proc::ProcessTree,
    input: ChildStdin,
    output: ChildStdout,
    expires: Instant,
}

impl Worker {
    fn spawn(installation: &Installation, fallback: bool) -> io::Result<Self> {
        let project = &installation.project;
        let data = tts::cache_dir().join("voicestudio-worker");
        fs::create_dir_all(&data)?;
        let mut cmd = interpreter(&installation.environment, fallback);
        cmd.current_dir(project).args(["-s", "-u"]);
        match installation.model {
            Model::OmniVoice => cmd
                .env("OMNIVOICE_MODEL", &installation.weights)
                .env("PYTHONPATH", project)
                .args(["-c", include_str!("voice_studio/omnivoice_worker.py")]),
            Model::VoxCpm2 => cmd
                .env("OMNIVOICE_VOXCPM_MODEL", &installation.weights)
                .env("NUMBA_CACHE_DIR", std::path::absolute(data.join("numba"))?)
                .env_remove("PYTHONPATH"),
        };
        cmd.env_remove("PYTHONHOME")
            .env_remove("PYTHONEXECUTABLE")
            .arg(project.join(installation.model.script()))
            .env("OMNIVOICE_DATA_DIR", data.canonicalize()?)
            .env("OMNIVOICE_PRELOAD_TTS_ASR", "0")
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
        Ok(Self {
            installation: installation.clone(),
            tree: proc::ProcessTree::attach(
                child
                    .id()
                    .ok_or_else(|| io::Error::other("VoiceStudio exited"))?,
            ),
            input: child.stdin.take().expect("piped stdin"),
            output: child.stdout.take().expect("piped stdout"),
            child,
            expires: Instant::now() + IDLE,
        })
    }

    async fn ready(&mut self) -> io::Result<()> {
        let ready = self
            .read_frame()
            .await
            .map_err(|e| io::Error::new(e.kind(), format!("VoiceStudio startup: {e}")))?;
        if ready["op"] != "ready" || ready["engine"] != self.installation.model.engine() {
            return Err(io::Error::other("Unexpected VoiceStudio worker"));
        }
        Ok(())
    }

    async fn stop(mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            self.tree.kill();
            if !matches!(
                timeout(Duration::from_secs(2), self.child.wait()).await,
                Ok(Ok(_))
            ) {
                tracing::warn!("VoiceStudio worker did not confirm exit");
            }
        }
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
                Some("audio") => return decode_audio(&frame, self.installation.model),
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

fn decode_audio(frame: &Value, model: Model) -> io::Result<Vec<u8>> {
    let pcm = STANDARD
        .decode(frame["audio_pcm_b64"].as_str().unwrap_or_default())
        .map_err(io::Error::other)?;
    if frame["audio_format"] != "s16le"
        || frame["sample_rate"] != model.rate()
        || pcm.is_empty()
        || pcm.len() % 2 != 0
        || frame["n_samples"].as_u64() != Some((pcm.len() / 2) as u64)
    {
        return Err(io::Error::other("Invalid VoiceStudio audio"));
    }
    let samples = if model == Model::VoxCpm2 {
        trim_silence(&pcm, model.rate())
    } else {
        &pcm
    };
    Ok(tts::pcm_to_wav(samples, model.rate()))
}

fn trim_silence(pcm: &[u8], rate: u32) -> &[u8] {
    let levels = pcm
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs());
    let peak = levels.clone().max().unwrap_or_default();
    if peak < 104 {
        return pcm;
    }
    let floor = (peak as f32 * 0.00562).clamp(10.0, 58.0) as u16;
    let end = levels.rev().take_while(|v| *v <= floor).count();
    let trim = end.saturating_sub(rate as usize * 3 / 10);
    &pcm[..pcm.len() - trim * 2]
}

#[derive(Default)]
struct Slot {
    worker: Option<Worker>,
    failed: Option<(Instant, &'static str)>,
}

impl Slot {
    async fn stop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.stop().await;
        }
    }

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

#[derive(Clone)]
pub struct VoiceStudio {
    worker: Arc<Mutex<Slot>>,
    stopping: watch::Sender<bool>,
}

impl Default for VoiceStudio {
    fn default() -> Self {
        Self {
            worker: Default::default(),
            stopping: watch::channel(false).0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    #[default]
    Normal,
    Whisper,
    Hurried,
    Slow,
    Sigh,
    Laughter,
    Surprise,
    Grumble,
}

impl Delivery {
    fn apply(self, request: &mut Value) {
        match self {
            Self::Normal => {}
            Self::Whisper => request["instruct"] = json!("whisper"),
            Self::Hurried => request["speed"] = json!(1.10),
            Self::Slow => request["speed"] = json!(0.90),
            Self::Sigh => request["reaction"] = json!("[sigh]"),
            Self::Laughter => request["reaction"] = json!("[laughter]"),
            Self::Surprise => request["reaction"] = json!("[surprise-ah]"),
            Self::Grumble => request["reaction"] = json!("[dissatisfaction-hnn]"),
        }
    }
}

pub enum Voice<'a> {
    Design(&'a str),
    Reference {
        wav: &'a Path,
        transcript: &'a str,
        delivery: Delivery,
    },
}

impl Voice<'_> {
    fn request(self, model: Model, text: &str, language: &str, seed: u32) -> Value {
        let mut request = json!({"op":"synthesize", "text":text, "seed":seed});
        if model == Model::OmniVoice {
            request["num_step"] = json!(16);
            request["language"] = json!(language);
        }
        match self {
            Self::Design(description) => {
                let field = if model == Model::VoxCpm2 {
                    "description"
                } else {
                    "instruct"
                };
                request[field] = json!(description);
            }
            Self::Reference {
                wav,
                transcript,
                delivery,
            } => {
                request["ref_audio"] = json!(wav);
                request["ref_text"] = json!(transcript);
                if model == Model::OmniVoice {
                    delivery.apply(&mut request);
                }
            }
        }
        request
    }
}

impl VoiceStudio {
    pub fn status(&self) -> &'static str {
        let Ok(mut slot) = self.worker.try_lock() else {
            return "busy";
        };
        slot.check();
        if slot.worker.is_some() {
            "ready"
        } else if let Some((_, status)) = slot.failed {
            status
        } else {
            "idle"
        }
    }

    pub async fn unload(&self) {
        let mut slot = self.worker.lock().await;
        slot.stop().await;
        slot.failed = None;
    }

    pub async fn shutdown(&self) {
        self.stopping.send_replace(true);
        self.unload().await;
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
                    guard.stop().await;
                    break;
                }
                deadline = current.expires;
            }
        });
    }

    pub async fn synthesize(
        &self,
        target: Target<'_>,
        text: &str,
        language: &str,
        seed: u32,
        voice: Voice<'_>,
        probe: bool,
    ) -> io::Result<Vec<u8>> {
        let installation = Installation::discover(target.runtime, target.model)
            .ok_or_else(|| io::Error::other("VoiceStudio is not installed"))?;
        let request = voice.request(target.model, text, language, seed);
        self.run_request(installation, request, probe).await
    }

    async fn run_request(
        &self,
        installation: Installation,
        request: Value,
        probe: bool,
    ) -> io::Result<Vec<u8>> {
        let mut slot = self.worker.lock().await;
        slot.check();
        if !probe
            && slot
                .failed
                .is_some_and(|(t, _)| t.elapsed() < Duration::from_secs(5))
        {
            return Err(io::Error::other("VoiceStudio is recovering"));
        }
        if slot
            .worker
            .as_ref()
            .is_some_and(|w| w.installation != installation)
        {
            slot.stop().await;
        }
        let mut current = slot.worker.take();
        let mut stopping = self.stopping.subscribe();
        for attempt in 0..=1 {
            let mut failure = "startup_failed";
            let result = tokio::select! {
                biased;
                _ = stopping.wait_for(|stop| *stop) => {
                    Err(io::Error::new(io::ErrorKind::Interrupted, "VoiceStudio shutting down"))
                }
                result = async {
                    let worker = match current.as_mut() {
                        Some(worker) => worker,
                        None => {
                            let worker = current.insert(Worker::spawn(&installation, attempt != 0)?);
                            timeout(Duration::from_secs(30), worker.ready()).await??;
                            self.expire_when_idle(worker.child.id());
                            worker
                        }
                    };
                    failure = "failed";
                    let wav = timeout(Duration::from_secs(180), worker.generate(&request)).await??;
                    worker.expires = Instant::now() + IDLE;
                    Ok::<_, io::Error>(wav)
                } => result,
            };
            if result.is_err() {
                if let Some(worker) = current.take() {
                    worker.stop().await;
                }
            }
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
                Err(error) if *stopping.borrow() => return Err(error),
                Err(error) => {
                    slot.failed = Some((Instant::now(), failure));
                    return Err(error);
                }
                Ok(wav) => {
                    slot.worker = current;
                    slot.failed = None;
                    return Ok(wav);
                }
            }
        }
        unreachable!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_installation(root: &Path) -> Installation {
        Installation {
            project: root.into(),
            environment: root.into(),
            weights: root.into(),
            model: Model::OmniVoice,
        }
    }

    #[tokio::test]
    async fn distinguishes_launch_errors_and_does_not_restart_after_shutdown() {
        let root = tempfile::tempdir().unwrap();
        let studio = VoiceStudio::default();
        let installation = mock_installation(root.path());
        assert!(studio
            .run_request(installation.clone(), json!({}), true)
            .await
            .is_err());
        assert_eq!(studio.status(), "startup_failed");
        studio.shutdown().await;
        let err = studio
            .run_request(installation, json!({}), true)
            .await
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert_eq!(studio.status(), "idle");
    }

    #[tokio::test]
    async fn shutdown_interrupts_an_active_worker() {
        let root = tempfile::tempdir().unwrap();
        let studio = VoiceStudio::default();
        let installation = mock_installation(root.path());
        #[cfg(windows)]
        let mut cmd = Command::new("powershell.exe");
        #[cfg(windows)]
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 30",
        ]);
        #[cfg(unix)]
        let mut cmd = Command::new("sleep");
        #[cfg(unix)]
        cmd.arg("30");
        proc::no_window(&mut cmd);
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        studio.worker.lock().await.worker = Some(Worker {
            installation: installation.clone(),
            tree: proc::ProcessTree::attach(child.id().unwrap()),
            input: child.stdin.take().unwrap(),
            output: child.stdout.take().unwrap(),
            child,
            expires: Instant::now() + IDLE,
        });
        let client = studio.clone();
        let request =
            tokio::spawn(async move { client.run_request(installation, json!({}), true).await });
        timeout(Duration::from_secs(4), async {
            while studio.status() != "busy" {
                tokio::task::yield_now().await;
            }
            studio.shutdown().await;
        })
        .await
        .unwrap();
        assert_eq!(
            request.await.unwrap().unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(studio.status(), "idle");
    }

    #[test]
    fn accepts_runtime_root_and_project_but_not_an_incomplete_installation() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        fs::create_dir_all(python(&project).parent().unwrap()).unwrap();
        fs::write(python(&project), "").unwrap();
        assert!(runtime_project(tmp.path(), Model::OmniVoice).is_none());
        fs::create_dir_all(project.join(Model::OmniVoice.script()).parent().unwrap()).unwrap();
        fs::write(project.join(Model::OmniVoice.script()), "").unwrap();
        assert_eq!(
            runtime_project(tmp.path(), Model::OmniVoice),
            Some(project.clone())
        );
        assert_eq!(
            runtime_project(&project, Model::OmniVoice),
            Some(project.clone())
        );
    }

    #[test]
    fn omnivoice_delivery_only_changes_the_spoken_line() {
        for (delivery, reaction, instruct, speed) in [
            (Delivery::Normal, None, None, None),
            (Delivery::Whisper, None, Some("whisper"), None),
            (Delivery::Slow, None, None, Some(0.9)),
            (Delivery::Hurried, None, None, Some(1.1)),
            (Delivery::Sigh, Some("[sigh]"), None, None),
            (Delivery::Laughter, Some("[laughter]"), None, None),
            (Delivery::Surprise, Some("[surprise-ah]"), None, None),
            (Delivery::Grumble, Some("[dissatisfaction-hnn]"), None, None),
        ] {
            let request = Voice::Reference {
                wav: Path::new("reference.wav"),
                transcript: "Образец.",
                delivery,
            }
            .request(Model::OmniVoice, "Успели.", "ru", 8);
            assert_eq!(request["text"], "Успели.");
            assert_eq!(request["reaction"].as_str(), reaction);
            assert_eq!(request["ref_text"], "Образец.");
            assert_eq!(request["ref_audio"], "reference.wav");
            assert_eq!(request["instruct"].as_str(), instruct);
            assert_eq!(request["speed"].as_f64(), speed);
            assert_eq!(request["seed"], 8);
            assert_eq!(request["num_step"], 16);
        }
    }

    #[test]
    fn voxcpm2_uses_description_and_reference_modes_at_48khz() {
        let model = Model::VoxCpm2;
        let design = Voice::Design("Warm baritone").request(model, "Hello", "en", 3);
        assert_eq!(design["description"], "Warm baritone");
        assert!(design.get("instruct").is_none());
        let reference = Voice::Reference {
            wav: Path::new("reference.wav"),
            transcript: "Hello",
            delivery: Delivery::Whisper,
        }
        .request(model, "Good morning", "en", 4);
        assert_eq!(reference["ref_text"], "Hello");
        assert_eq!(reference["ref_audio"], "reference.wav");
        assert!(reference.get("description").is_none());
        assert!(reference.get("instruct").is_none());
        let frame = json!({"audio_pcm_b64":"AAE=", "sample_rate":48000, "audio_format":"s16le", "n_samples":1});
        let wav = decode_audio(&frame, model).unwrap();
        assert_eq!(wav[24..28], 48000_u32.to_le_bytes());
        assert!(decode_audio(&frame, Model::OmniVoice).is_err());
    }

    #[test]
    fn vox_requires_its_own_complete_installation_and_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let project = root.join("project");
        let model = Model::VoxCpm2;
        let script = project.join(model.script());
        let checkpoint = root.join("models/models--openbmb--VoxCPM2/snapshots/test");
        let env = root.join("data/engines/voxcpm2/voxcpm2");
        for file in [script, python(&project), python(&env)] {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "").unwrap();
        }
        fs::create_dir_all(&checkpoint).unwrap();
        for file in [
            "config.json",
            "audiovae.pth",
            "tokenizer.json",
            "model.safetensors.part",
        ] {
            fs::write(checkpoint.join(file), "").unwrap();
        }
        assert!(!complete_model(&checkpoint, model));
        fs::write(checkpoint.join("model.safetensors"), "").unwrap();
        assert!(complete_model(&checkpoint, model));
        assert!(!complete_model(&checkpoint, Model::OmniVoice));
        if path_from_env("OMNIVOICE_VOXCPM2_DIR").is_none()
            && path_from_env("GM_VOICESTUDIO_VOXCPM2_MODEL").is_none()
        {
            assert!(Installation::discover(root.to_str().unwrap(), model).is_none());
            fs::write(env.join(".voicestudio_install_complete"), "").unwrap();
            let installed = Installation::discover(root.to_str().unwrap(), model).unwrap();
            assert_eq!(installed.environment, env);
            assert_eq!(installed.weights, checkpoint);
        }
    }

    #[test]
    fn rejects_truncated_audio_before_caching() {
        let mut audio = json!({"audio_pcm_b64":"AAE=", "sample_rate":24000, "audio_format":"s16le", "n_samples":2});
        assert!(decode_audio(&audio, Model::OmniVoice).is_err());
        audio["n_samples"] = json!(1);
        assert_eq!(
            &decode_audio(&audio, Model::OmniVoice).unwrap()[44..],
            &[0, 1]
        );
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
        assert_eq!(cached_model(tmp.path(), Model::OmniVoice), Some(good));
    }
}
