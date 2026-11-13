use std::path::Path;
use std::time::Duration;

pub(crate) async fn wait_for_shutdown(stop_file: Option<&Path>) {
    let stop_signal = async {
        let Some(path) = stop_file else {
            std::future::pending::<()>().await;
            return;
        };
        while !path.is_file() {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    tokio::select! {
        _ = stop_signal => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}
