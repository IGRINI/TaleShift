use std::future::IntoFuture;
use std::io;
use std::net::Ipv4Addr;
use std::num::NonZeroU64;
use std::path::PathBuf;
use std::process::Stdio;

use gml_server::AppState;
use tokio::net::TcpListener;
use tokio::process::{Child, Command};

use super::env_str;

fn id(name: &str) -> io::Result<Option<NonZeroU64>> {
    let value = env_str(name, "");
    if value.is_empty() {
        return Ok(None);
    }
    value
        .trim()
        .parse()
        .map(Some)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, format!("invalid {name}")))
}

fn start_tunnel() -> io::Result<Option<Child>> {
    let token = env_str("GM_TELEGRAM_TUNNEL_TOKEN_FILE", "");
    if token.is_empty() {
        return Ok(None);
    }
    if !PathBuf::from(&token).is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "missing tunnel token file",
        ));
    }
    let mut command = Command::new(env_str("GM_TELEGRAM_CLOUDFLARED", "cloudflared"));
    command.env_clear();
    for key in [
        "PATH",
        "SystemRoot",
        "TEMP",
        "TMP",
        "HOME",
        "USERPROFILE",
        "LOCALAPPDATA",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
        .args([
            "tunnel",
            "--no-autoupdate",
            "--loglevel",
            "warn",
            "run",
            "--token-file",
        ])
        .arg(token)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map(Some)
}

pub(super) async fn start(state: AppState) -> io::Result<()> {
    let port = env_str("GM_TELEGRAM_PORT", "");
    if port.is_empty() {
        return Ok(());
    }
    let port = port
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|&p| p != 0)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid GM_TELEGRAM_PORT"))?;
    let bot = id("GM_TELEGRAM_BOT_ID")?;
    let owner = id("GM_TELEGRAM_USER_ID")?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let router = gml_server::telegram::router(state, bot, owner);
    let tunnel = start_tunnel()?;
    let mode = if bot.is_some() && owner.is_some() {
        "owner only"
    } else {
        "setup only"
    };
    println!("Telegram Mini App: http://127.0.0.1:{port} ({mode})");
    tokio::spawn(async move {
        let server = axum::serve(listener, router).into_future();
        tokio::pin!(server);
        if let Some(mut child) = tunnel {
            tokio::select! {
                result = &mut server => {
                    eprintln!("Telegram listener stopped: {result:?}");
                    return;
                }
                result = child.wait() => eprintln!("Telegram tunnel stopped: {result:?}"),
            }
        }
        if let Err(error) = server.await {
            eprintln!("Telegram listener stopped: {error}");
        }
    });
    Ok(())
}
