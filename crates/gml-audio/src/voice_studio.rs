use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use base64::{engine::general_purpose::STANDARD, Engine};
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

    fn engine(self) -> &'static str {
        match self {
            Self::OmniVoice => "omnivoice",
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

const VOX_SCRIPT: &str = "backend/engines/voxcpm2_subprocess/main.py";
const CAPACITY: usize = 16;
const IDLE: Duration = Duration::from_secs(5 * 60);
const MAX_FRAME: usize = 64 * 1024 * 1024;

mod installation;
use installation::{interpreter, Installation};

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
        let mut cmd = interpreter(&installation.environment, fallback);
        cmd.current_dir(project)
            .env_remove("PYTHONPATH")
            .env_remove("PYTHONHOME")
            .env_remove("PYTHONEXECUTABLE");
        match installation.model {
            Model::OmniVoice => {
                cmd.env("OMNIVOICE_MODEL", &installation.weights)
                    .env("HF_HUB_DISABLE_TELEMETRY", "1")
                    .args([
                        "-I",
                        "-B",
                        "-u",
                        "-X",
                        "utf8",
                        "-c",
                        include_str!("../../../sidecar/omnivoice_worker.py"),
                    ]);
            }
            Model::VoxCpm2 => {
                let data = tts::cache_dir().join("voicestudio-worker");
                fs::create_dir_all(&data)?;
                cmd.env("OMNIVOICE_VOXCPM_MODEL", &installation.weights)
                    .env("NUMBA_CACHE_DIR", std::path::absolute(data.join("numba"))?)
                    .env("OMNIVOICE_DATA_DIR", data.canonicalize()?)
                    .env("OMNIVOICE_PRELOAD_TTS_ASR", "0")
                    .args(["-s", "-u"])
                    .arg(project.join(VOX_SCRIPT));
            }
        }
        cmd.env("PYTHONUTF8", "1")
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
                        tracing::warn!(marker, "Speech interpreter error");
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
            .map_err(|e| io::Error::new(e.kind(), format!("Speech startup: {e}")))?;
        if ready["op"] != "ready" || ready["engine"] != self.installation.model.engine() {
            return Err(io::Error::other("Unexpected Speech worker"));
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
                tracing::warn!("Speech worker did not confirm exit");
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
                    format!("Speech worker disconnected (exit {code:?})"),
                ));
            }
            Err(e) => return Err(e),
        };
        if len == 0 || len > MAX_FRAME {
            return Err(io::Error::other("Invalid speech frame size"));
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
                Some("profile") if matches!(request["op"].as_str(), Some("design" | "clone")) => {
                    let bytes = STANDARD
                        .decode(frame["profile"].as_str().unwrap_or_default())
                        .map_err(io::Error::other)?;
                    if !(128..=65536).contains(&bytes.len()) {
                        return Err(io::Error::other("Invalid OmniVoice profile size"));
                    }
                    return Ok(bytes);
                }
                Some("audio") if request["op"] == "synthesize" => {
                    return decode_audio(&frame, self.installation.model)
                }
                Some("error") if frame["message"] == "InvalidSample" => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Invalid voice sample",
                    ));
                }
                Some("error") if frame["message"] == "UnusableSpeech" => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "No usable speech",
                    ));
                }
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
                        "Speech synthesis failed ({category})"
                    )));
                }
                _ => return Err(io::Error::other("Invalid speech response")),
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
        return Err(io::Error::other("Invalid speech audio"));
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
    capacity: Arc<tokio::sync::Semaphore>,
}

impl Default for VoiceStudio {
    fn default() -> Self {
        Self {
            worker: Default::default(),
            stopping: watch::channel(false).0,
            capacity: Arc::new(tokio::sync::Semaphore::new(CAPACITY)),
        }
    }
}

pub enum Voice<'a> {
    Design(&'a str),
    Clone(&'a str),
    Profile {
        bytes: &'a [u8],
        style: &'a crate::omnivoice::Style,
    },
    Reference {
        wav: &'a Path,
        transcript: &'a str,
    },
}

impl Voice<'_> {
    fn request(self, model: Model, text: &str, language: &str, seed: u32) -> Value {
        let mut request = json!({"op":"synthesize", "text":text, "seed":seed});
        if model == Model::OmniVoice {
            request["language"] = json!(language);
        }
        match self {
            Self::Design(description) if model == Model::OmniVoice => {
                request["op"] = json!("design");
                request["instruct"] = json!(description);
            }
            Self::Design(description) => request["description"] = json!(description),
            Self::Clone(wav) => {
                request["op"] = json!("clone");
                request["wav"] = json!(wav);
            }
            Self::Profile { bytes, style } => {
                request["profile"] = json!(STANDARD.encode(bytes));
                style.apply(&mut request);
            }
            Self::Reference { wav, transcript } => {
                request["ref_audio"] = json!(wav);
                request["ref_text"] = json!(transcript);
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
        let mut deadline = Instant::now() + IDLE;
        tokio::spawn(async move {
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
            .ok_or_else(|| io::Error::other("Speech engine is not installed"))?;
        let request = voice.request(target.model, text, language, seed);
        let permit = self
            .capacity
            .clone()
            .try_acquire_owned()
            .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "Speech queue full"))?;
        let mut slot = self.worker.clone().lock_owned().await;
        let engine = self.clone();
        tokio::spawn(async move {
            let _permit = permit;
            engine
                .run_locked(&mut slot, installation, request, probe)
                .await
        })
        .await
        .map_err(io::Error::other)?
    }

    pub fn pending(&self) -> usize {
        CAPACITY - self.capacity.available_permits()
    }

    #[cfg(test)]
    async fn run_request(
        &self,
        installation: Installation,
        request: Value,
        probe: bool,
    ) -> io::Result<Vec<u8>> {
        let mut slot = self.worker.lock().await;
        self.run_locked(&mut slot, installation, request, probe)
            .await
    }

    async fn run_locked(
        &self,
        slot: &mut Slot,
        installation: Installation,
        request: Value,
        probe: bool,
    ) -> io::Result<Vec<u8>> {
        slot.check();
        if !probe
            && slot
                .failed
                .is_some_and(|(t, _)| t.elapsed() < Duration::from_secs(5))
        {
            return Err(io::Error::other("Speech engine is recovering"));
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
                    Err(io::Error::new(io::ErrorKind::Interrupted, "Speech engine shutting down"))
                }
                result = async {
                    let worker = match current.as_mut() {
                        Some(worker) => worker,
                        None => {
                            let worker = current.insert(Worker::spawn(&installation, attempt != 0)?);
                            timeout(Duration::from_secs(90), worker.ready()).await??;
                            self.expire_when_idle(worker.child.id());
                            worker
                        }
                    };
                    failure = "failed";
                    let result = timeout(Duration::from_secs(180), worker.generate(&request)).await?;
                    worker.expires = Instant::now() + IDLE;
                    result
                } => result,
            };
            if result.as_ref().is_err_and(|e| {
                matches!(
                    e.kind(),
                    io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData
                )
            }) {
                slot.worker = current;
                slot.failed = None;
                return result;
            }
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
                    tracing::warn!(%error, "Restarting disconnected speech worker");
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
    use installation::*;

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

    fn sleeping_worker(installation: Installation) -> Worker {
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
        Worker {
            installation,
            tree: proc::ProcessTree::attach(child.id().unwrap()),
            input: child.stdin.take().unwrap(),
            output: child.stdout.take().unwrap(),
            child,
            expires: Instant::now() + IDLE,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn unloads_after_five_idle_minutes_even_if_a_job_crosses_the_first_deadline() {
        let studio = VoiceStudio::default();
        let worker = sleeping_worker(mock_installation(Path::new(".")));
        studio.expire_when_idle(worker.child.id());
        studio.worker.lock().await.worker = Some(worker);

        tokio::time::sleep(Duration::from_secs(299)).await;
        assert_eq!(studio.status(), "ready");
        {
            let mut slot = studio.worker.lock().await;
            tokio::time::sleep(Duration::from_secs(2)).await;
            slot.worker.as_mut().unwrap().expires = Instant::now() + IDLE;
        }
        tokio::time::sleep(Duration::from_secs(299)).await;
        assert_eq!(studio.status(), "ready");
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(studio.worker.lock().await.worker.is_none());
    }

    #[tokio::test]
    async fn shutdown_interrupts_an_active_worker() {
        let root = tempfile::tempdir().unwrap();
        let studio = VoiceStudio::default();
        let installation = mock_installation(root.path());
        studio.worker.lock().await.worker = Some(sleeping_worker(installation.clone()));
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
        assert!(runtime_project(tmp.path()).is_none());
        fs::create_dir_all(project.join(VOX_SCRIPT).parent().unwrap()).unwrap();
        fs::write(project.join(VOX_SCRIPT), "").unwrap();
        assert_eq!(runtime_project(tmp.path()), Some(project.clone()));
        assert_eq!(runtime_project(&project), Some(project.clone()));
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
        let script = project.join(VOX_SCRIPT);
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
            "tokenizer_config.json",
            "audio_tokenizer/preprocessor_config.json",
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
