//! Local control API for NEXUS Hub: a Unix socket in `$XDG_RUNTIME_DIR/nexus/` that
//! only this user's processes may use. See `crate::proto` for the format.

use super::Host;
use crate::proto::{HostConfig, Request, Response};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

pub fn bind(path: &Path) -> Result<UnixListener, String> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(dir) = path.parent() {
        super::store::private_dir(dir)?;
    }
    // A socket left by an earlier run: only remove it if nobody answers on it.
    if path.exists() {
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(format!("another nexus-vd-host is already running ({})", path.display()));
        }
        std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let l = UnixListener::bind(path).map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    Ok(l)
}

pub async fn serve(host: Arc<Host>, listener: UnixListener, shutdown: tokio::sync::mpsc::Sender<()>) {
    let uid = unsafe { libc::getuid() };
    loop {
        let Ok((stream, _)) = listener.accept().await else { continue };
        match stream.peer_cred() {
            Ok(c) if c.uid() == uid => {}
            Ok(c) => {
                log::warn!("refused a control connection from uid {}", c.uid());
                continue;
            }
            Err(e) => {
                log::warn!("refused a control connection: {e}");
                continue;
            }
        }
        let (host, shutdown) = (host.clone(), shutdown.clone());
        tokio::spawn(async move { client(host, stream, shutdown).await });
    }
}

async fn client(host: Arc<Host>, stream: UnixStream, shutdown: tokio::sync::mpsc::Sender<()>) {
    let (r, mut w) = stream.into_split();
    let mut lines = BufReader::new(r).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let req: Request = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                let _ = write(&mut w, &Response { id: 0, ok: false, data: Value::Null, error: Some(format!("bad request: {e}")) }).await;
                continue;
            }
        };
        if req.cmd == "subscribe" {
            let mut rx = host.events.subscribe();
            if write(&mut w, &Response { id: req.id, ok: true, data: Value::Null, error: None }).await.is_err() {
                return;
            }
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let mut s = serde_json::to_string(&ev).unwrap_or_default();
                        s.push('\n');
                        if w.write_all(s.as_bytes()).await.is_err() {
                            return;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let _ = w.write_all(b"{\"event\":\"changed\"}\n").await;
                    }
                    Err(_) => return,
                }
            }
        }
        let res = handle(&host, &req.cmd, &req.args).await;
        let resp = match res {
            Ok(data) => Response { id: req.id, ok: true, data, error: None },
            Err(e) => Response { id: req.id, ok: false, data: Value::Null, error: Some(e) },
        };
        if write(&mut w, &resp).await.is_err() {
            return;
        }
        if req.cmd == "shutdown" {
            let _ = shutdown.send(()).await;
        }
    }
}

async fn write(w: &mut tokio::net::unix::OwnedWriteHalf, r: &Response) -> std::io::Result<()> {
    let mut s = serde_json::to_string(r).unwrap_or_default();
    s.push('\n');
    w.write_all(s.as_bytes()).await
}

fn str_arg<'a>(args: &'a Value, k: &str) -> Result<&'a str, String> {
    args[k].as_str().ok_or_else(|| format!("missing {k}"))
}

async fn handle(host: &Arc<Host>, cmd: &str, args: &Value) -> Result<Value, String> {
    match cmd {
        "ping" => Ok(json!({"version": env!("CARGO_PKG_VERSION")})),
        "configure" => {
            let cfg: HostConfig = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            host.configure(cfg).await?;
            Ok(to(&host.status()))
        }
        "status" => Ok(to(&host.status())),
        "platform" => {
            let port = host.port();
            let checks = tokio::task::spawn_blocking(move || super::platform::checks(port)).await.map_err(|e| e.to_string())?;
            Ok(to(&checks))
        }
        "displays" => {
            let d = tokio::task::spawn_blocking(super::platform::displays).await.map_err(|e| e.to_string())?;
            Ok(to(&d))
        }
        "pair_start" => Ok(to(&host.pair_start()?)),
        "pair_cancel" => {
            host.pair_cancel();
            Ok(Value::Null)
        }
        "pair_decide" => {
            host.pair_decide(str_arg(args, "id")?, args["accept"].as_bool().unwrap_or(false))?;
            Ok(Value::Null)
        }
        "device_rename" => {
            host.device_rename(str_arg(args, "id")?, str_arg(args, "name")?)?;
            Ok(Value::Null)
        }
        "device_revoke" => {
            host.device_revoke(str_arg(args, "id")?)?;
            Ok(Value::Null)
        }
        "device_disconnect" => Ok(json!(host.disconnect(str_arg(args, "id")?))),
        "device_allow_view" => {
            host.device_allow_view(str_arg(args, "id")?, args["allow"].as_bool().unwrap_or(false))?;
            Ok(Value::Null)
        }
        "device_allow_input" => {
            host.device_allow_input(str_arg(args, "id")?, args["allow"].as_bool().unwrap_or(false))?;
            Ok(Value::Null)
        }
        // Ends remote control now and forgets that it was allowed in the system dialog.
        "input_forget" => {
            host.input.close(host, true);
            Ok(Value::Null)
        }
        "view_decide" => {
            host.mirror.decide(host, str_arg(args, "id")?, str_arg(args, "decision")?)?;
            Ok(Value::Null)
        }
        "mirror_stop" => {
            match args["conn"].as_u64() {
                Some(c) => {
                    host.mirror.stop_viewer(c, Some("Stopped from NEXUS Hub on the computer."));
                }
                None => host.mirror.stop_all("Screen sharing was stopped from NEXUS Hub on the computer.").await,
            }
            host.changed();
            Ok(Value::Null)
        }
        "mirror_quality" => {
            let q: crate::proto::Quality = serde_json::from_value(args["quality"].clone()).map_err(|e| e.to_string())?;
            let id = args["session"].as_u64().or_else(|| host.mirror.mirror_session()).ok_or("Nothing is being shared.")?;
            host.mirror.set_quality(id, q);
            host.changed();
            Ok(Value::Null)
        }
        "session_stop" => {
            let id = args["id"].as_u64().ok_or("missing id")?;
            if !host.mirror.stop_session(id, "Stopped from NEXUS Hub on the computer.").await {
                return Err("That session has already ended.".into());
            }
            host.changed();
            Ok(Value::Null)
        }
        "mirror_forget_source" => {
            super::capture::forget_token(&host.data_dir, args["virtual"].as_bool().unwrap_or(false));
            host.changed();
            Ok(Value::Null)
        }
        "device_placement" => {
            host.device_placement(str_arg(args, "id")?, placement(args)?).await?;
            Ok(Value::Null)
        }
        "display_place" => {
            host.display_place(str_arg(args, "output")?, placement(args)?).await?;
            Ok(Value::Null)
        }
        "layout_save" => {
            let entries = match &args["entries"] {
                Value::Null => None,
                v => Some(serde_json::from_value(v.clone()).map_err(|e| e.to_string())?),
            };
            Ok(to(&host.layout_save(str_arg(args, "name")?, entries)?))
        }
        "layout_apply" => Ok(json!(host.layout_apply(str_arg(args, "id")?).await?)),
        "layout_stop" => {
            host.layout_stop().await?;
            Ok(Value::Null)
        }
        "layout_delete" => {
            host.layout_delete(str_arg(args, "id")?)?;
            Ok(Value::Null)
        }
        "layout_rename" => {
            host.layout_rename(str_arg(args, "id")?, str_arg(args, "name")?)?;
            Ok(Value::Null)
        }
        "encoders" => {
            let fresh = args["fresh"].as_bool().unwrap_or(false);
            let v = tokio::task::spawn_blocking(move || super::capture::encoders(fresh)).await.map_err(|e| e.to_string())??;
            Ok(to(&v))
        }
        "shutdown" => Ok(Value::Null),
        _ => Err(format!("unknown command {cmd}")),
    }
}

fn placement(args: &Value) -> Result<crate::proto::Placement, String> {
    serde_json::from_value(args["placement"].clone()).map_err(|e| format!("placement: {e}"))
}

fn to<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or_default()
}
