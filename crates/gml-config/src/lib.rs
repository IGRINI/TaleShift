//! gml-config — startup `Config` + dynamic `RuntimeSettings`.
//!
//! Faithful port of `gm-lab/config.py` and `gm-lab/runtime_settings.py`
//! (PORT_PLAN.md §3.2, §4.2). Two layers:
//!
//! - [`config`] — the static layer: hand-rolled `.env` loader ([`load_dotenv`]),
//!   [`env_bool`], and the immutable [`Config`] struct holding every
//!   env-derived constant with exact env var names and defaults.
//! - [`runtime_settings`] — the dynamic layer: [`RuntimeSettings`] with atomic
//!   JSON persistence (sorted keys, raw UTF-8, trailing newline), a thread-safe
//!   cache, validation/clamp/normalize/migration, and model-capability
//!   reconciliation.
//!
//! Role strings come from `gml_types::Role` / `REASONING_ROLES` (the single
//! source of truth); they are re-exported here for convenience.

pub mod api_key;
pub mod comfy;
pub mod config;
mod narration_style;
pub mod rag;
pub mod runtime_settings;

pub const GM_CONTEXT_PRESETS: [i64; 4] = [128_000, 256_000, 512_000, 1_000_000];
pub const DEFAULT_GM_CONTEXT_TOKENS: i64 = GM_CONTEXT_PRESETS[2];
pub const DEFAULT_COMPACT_INPUT_CHARS: i64 = 96_000;

pub use config::{
    env_bool, load_dotenv, load_dotenv_file, parse_dotenv, Config, SamplingPreset, REASONING_ROLES,
    SAMPLING_PLAIN, SAMPLING_THINK,
};
pub use gml_types::Role;
pub use runtime_settings::{
    advertised_reasoning_efforts, default_settings_path, supported_reasoning_efforts,
    ContentRating, RoleSettings, RuntimeSettings, SettingsMap, CODEX_IMAGE_MODEL,
    CODEX_IMAGE_REFERENCES, DEFAULT_GROK_MODEL, DEFAULT_IMAGE_STYLE, IMAGE_PROVIDERS, IMAGE_PROVIDER_CODEX,
    IMAGE_PROVIDER_GROK, IMAGE_PROVIDER_GROK_QUALITY, IMAGE_PROVIDER_LOCAL, IMAGE_PROVIDER_OPENAI,
    IMAGE_STYLE_MAX_CHARS, MAX_TOOL_HOPS_CAP, OPENAI_IMAGE_MODELS, OPENAI_IMAGE_REFERENCES,
    REASONING_EFFORTS, REASONING_SUMMARIES, TEXT_VERBOSITIES, TOOL_CHOICES,
};
