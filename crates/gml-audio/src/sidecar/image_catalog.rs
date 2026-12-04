use std::time::Duration;

use gml_config::comfy::ComfyTarget;
use serde_json::Value;
use tokio::process::Command;

use super::{default_inference_home, default_python, Sidecar};

impl Sidecar {
    /// Read ComfyUI model metadata even when the inference sidecar is stopped.
    pub async fn image_catalog(&self, target: ComfyTarget) -> Result<Value, String> {
        let mut command = Command::new(default_python(&default_inference_home()));
        command
            .args([
                "image_generation.py",
                "--catalog",
                target.family.as_str(),
                "--port",
            ])
            .arg(target.port.to_string())
            .current_dir(&self.cfg.spawn_dir)
            .envs(self.effective_envs())
            .kill_on_drop(true);
        crate::proc::no_window(&mut command);
        let output = tokio::time::timeout(Duration::from_secs(15), command.output())
            .await
            .map_err(|_| "ComfyUI catalog request timed out".to_string())?
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
    }
}
