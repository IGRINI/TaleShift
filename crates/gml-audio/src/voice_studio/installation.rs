use super::*;
use serde::Deserialize;
use std::env;

#[derive(Deserialize)]
struct RuntimeLocation {
    root: PathBuf,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Installation {
    pub(super) project: PathBuf,
    pub(super) model: Model,
    pub(super) weights: PathBuf,
    pub(super) environment: PathBuf,
}

pub(super) fn python(project: &Path) -> PathBuf {
    project.join(if cfg!(windows) {
        ".venv/Scripts/python.exe"
    } else {
        ".venv/bin/python"
    })
}

pub(super) fn runtime_project(root: &Path) -> Option<PathBuf> {
    [root.join("project"), root.to_path_buf()]
        .into_iter()
        .find(|path| {
            path.is_absolute() && python(path).is_file() && path.join(VOX_SCRIPT).is_file()
        })
}

pub(super) fn complete_model(path: &Path, model: Model) -> bool {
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
        "tokenizer_config.json",
        "audio_tokenizer/preprocessor_config.json",
        "audio_tokenizer/config.json",
        "audio_tokenizer/model.safetensors",
    ]
    .iter()
    .all(|file| path.join(file).is_file())
}

pub(super) fn cached_model(cache: &Path, model: Model) -> Option<PathBuf> {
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

pub(super) fn path_from_env(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

impl Installation {
    fn native() -> Option<Self> {
        let model = Model::OmniVoice;
        let home = crate::default_inference_home();
        let project = home.join("omnivoice");
        if !project.is_absolute()
            || !python(&project).is_file()
            || (cfg!(windows)
                && !project
                    .join(".venv/Lib/site-packages/omnivoice/__init__.py")
                    .is_file())
        {
            return None;
        }
        let managed = home.join("models/omnivoice");
        let weights = if let Some(path) =
            path_from_env("GM_OMNIVOICE_MODEL").or_else(|| path_from_env("GM_VOICESTUDIO_MODEL"))
        {
            (path.is_absolute() && complete_model(&path, model)).then_some(path)?
        } else if complete_model(&managed, model) {
            managed
        } else {
            [
                path_from_env("LOCALAPPDATA").map(|p| p.join("OmniVoice/hf_cache")),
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
            environment: project.clone(),
            project,
            weights,
            model,
        })
    }

    pub(super) fn discover(runtime: &str, model: Model) -> Option<Self> {
        if model == Model::OmniVoice {
            return Self::native();
        }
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
        let runtime = project.parent()?;
        let environment = {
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
        };
        let override_path = "GM_VOICESTUDIO_VOXCPM2_MODEL";
        let weights = if let Some(path) = path_from_env(override_path) {
            (path.is_absolute() && complete_model(&path, model)).then_some(path)?
        } else {
            [
                Some(runtime.join("models")),
                Some(runtime.join("models/hub")),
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

pub(super) fn interpreter(project: &Path, fallback: bool) -> Command {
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
