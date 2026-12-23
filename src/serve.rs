//! Web UI and HTTP API. Whoever holds the token can create sandboxes with
//! arbitrary mounts, so every API call requires it, also on localhost: any web
//! page the user visits can send requests there.

use crate::ops::{CreateReq, Exec, Ops};
use anyhow::{Context, Result};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct App {
    ops: Ops,
    token: String,
}
type S = State<Arc<App>>;

struct Fail(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for Fail {
    fn from(e: E) -> Fail {
        Fail(e.into())
    }
}
impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        (StatusCode::BAD_REQUEST, Json(json!({"error": format!("{:#}", self.0)}))).into_response()
    }
}
type R<T> = Result<Json<T>, Fail>;

fn token() -> Result<String> {
    if let Ok(t) = std::env::var("BOXVM_TOKEN") {
        anyhow::ensure!(t.len() >= 16, "BOXVM_TOKEN must have at least 16 characters");
        return Ok(t);
    }
    let p = crate::config::data_dir()?.join("web-token");
    if let Ok(t) = std::fs::read_to_string(&p) {
        if t.len() >= 32 {
            return Ok(t);
        }
    }
    let mut b = [0u8; 24];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    let t: String = b.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(p)?.write_all(t.as_bytes())?;
    Ok(t)
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (a, b)| x | (a ^ b)) == 0
}

/// Lets a program that started us as a helper take us down with it, even if it crashes.
fn exit_with_stdin() {
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        std::process::exit(0);
    });
}

pub fn main(ops: Ops, listen: std::net::SocketAddr, until_stdin_closes: bool) -> Result<()> {
    if until_stdin_closes {
        exit_with_stdin();
    }
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    rt.block_on(async {
        let app = Arc::new(App { ops, token: token()? });
        let api = Router::new()
            .route("/sandboxes", get(list).post(create))
            .route("/sandboxes/{name}", axum::routing::delete(remove))
            .route("/sandboxes/{name}/start", post(start))
            .route("/sandboxes/{name}/stop", post(stop))
            .route("/sandboxes/{name}/net", post(net))
            .route("/sandboxes/{name}/net/log", get(net_log))
            .route("/sandboxes/{name}/exec", post(exec))
            .route("/sandboxes/{name}/files", get(read_file).put(write_file))
            .route("/info", get(info))
            .layer(DefaultBodyLimit::max(crate::ops::FILE_CAP))
            .layer(middleware::from_fn_with_state(app.clone(), auth));
        let file = |kind: &'static str, body: &'static str| get(move || async move { ([(header::CONTENT_TYPE, kind)], body) });
        let router = Router::new()
            .nest("/api", api)
            .route("/ws/{name}", get(terminal)) // authenticates with its first message
            .route("/healthz", get(|| async { "ok" }))
            .route("/", file("text/html; charset=utf-8", include_str!("../web/index.html")))
            .route("/app.js", file("text/javascript", include_str!("../web/app.js")))
            .route("/style.css", file("text/css", include_str!("../web/style.css")))
            .route("/logo.svg", file("image/svg+xml", include_str!("../assets/logo.svg")))
            .route("/xterm.js", file("text/javascript", include_str!("../web/vendor/xterm.js")))
            .route("/addon-fit.js", file("text/javascript", include_str!("../web/vendor/addon-fit.js")))
            .route("/xterm.css", file("text/css", include_str!("../web/vendor/xterm.css")))
            .layer(middleware::map_response(harden))
            .with_state(app.clone());
        let l = tokio::net::TcpListener::bind(listen).await.with_context(|| format!("listening on {listen}"))?;
        if std::env::var_os("BOXVM_TOKEN").is_some() {
            println!("boxvm web UI: http://{}/", l.local_addr()?);
        } else {
            println!("boxvm web UI: http://{}/#token={}", l.local_addr()?, app.token);
        }
        axum::serve(l, router).await?;
        Ok(())
    })
}

async fn harden(mut r: Response) -> Response {
    let h = r.headers_mut();
    let csp = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(csp));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

async fn auth(State(app): S, req: Request, next: Next) -> Response {
    let given = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    if !given.is_some_and(|t| same(t, &app.token)) {
        return (StatusCode::UNAUTHORIZED, Json(json!({"error": "wrong or missing token"}))).into_response();
    }
    next.run(req).await
}

async fn info(State(a): S) -> Json<Value> {
    let presets: Vec<_> = crate::policy::PRESETS.iter().map(|(n, h)| json!({"name": n, "hosts": h})).collect();
    Json(json!({"version": env!("CARGO_PKG_VERSION"), "backend": if a.ops.cluster.is_some() { "kubernetes" } else { "local" },
        "default_image": crate::config::DEFAULT_IMAGE, "presets": presets}))
}

async fn list(State(a): S) -> R<Value> {
    Ok(Json(a.ops.list().await?))
}
async fn create(State(a): S, Json(r): Json<CreateReq>) -> R<Value> {
    a.ops.create(&r).await?;
    a.ops.start(&r.name).await.context("created, but it did not start")?;
    Ok(Json(json!({"name": r.name})))
}
async fn remove(State(a): S, Path(n): Path<String>) -> R<Value> {
    a.ops.remove(&n).await?;
    Ok(Json(json!({})))
}
async fn start(State(a): S, Path(n): Path<String>) -> R<Value> {
    a.ops.start(&n).await?;
    Ok(Json(json!({})))
}
async fn stop(State(a): S, Path(n): Path<String>) -> R<Value> {
    a.ops.stop(&n).await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct NetReq {
    action: String,
    rules: Vec<String>,
}
async fn net(State(a): S, Path(n): Path<String>, Json(r): Json<NetReq>) -> R<Value> {
    a.ops.net(&n, &r.action, &r.rules).await?;
    Ok(Json(json!({})))
}
async fn net_log(State(a): S, Path(n): Path<String>) -> R<Vec<Value>> {
    Ok(Json(a.ops.net_log(&n).await?))
}

#[derive(Deserialize)]
struct ExecReq {
    command: Vec<String>,
    workdir: Option<String>,
    user: Option<String>,
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    stdin: String,
    timeout_seconds: Option<u64>,
}
async fn exec(State(a): S, Path(n): Path<String>, Json(r): Json<ExecReq>) -> R<crate::ops::Output> {
    if r.command.is_empty() {
        return Err(anyhow::anyhow!("command is empty").into());
    }
    let timeout = r.timeout_seconds.map(Duration::from_secs);
    Ok(Json(a.ops.exec(&n, Exec { argv: r.command, workdir: r.workdir, user: r.user, env: r.env, stdin: r.stdin.into_bytes(), timeout }).await?))
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
}
async fn read_file(State(a): S, Path(n): Path<String>, Query(q): Query<FileQuery>) -> Result<Vec<u8>, Fail> {
    Ok(a.ops.read_file(&n, &q.path).await?)
}
async fn write_file(State(a): S, Path(n): Path<String>, Query(q): Query<FileQuery>, body: axum::body::Bytes) -> R<Value> {
    a.ops.write_file(&n, &q.path, &body).await?;
    Ok(Json(json!({})))
}

async fn terminal(State(a): S, Path(name): Path<String>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |mut s| async move {
        let first = tokio::time::timeout(Duration::from_secs(10), s.recv()).await;
        let ok = matches!(&first, Ok(Some(Ok(Message::Text(t)))) if same(t, &a.token));
        let r = if ok { shell(&a, &name, &mut s).await } else { Err(anyhow::anyhow!("wrong or missing token")) };
        if let Err(e) = r {
            let _ = s.send(Message::Text(format!("{e:#}").into())).await;
        }
        let _ = s.send(Message::Close(None)).await;
    })
}

/// Text frames from the browser are "rows,cols"; binary frames are keystrokes.
async fn shell(a: &App, name: &str, s: &mut WebSocket) -> Result<()> {
    crate::config::valid_name(name)?;
    let pty = nix::pty::openpty(None, None)?;
    nix::fcntl::fcntl(&pty.master, nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::FD_CLOEXEC))?;
    let mut c = a.ops.command(&["shell".into(), name.into()])?;
    c.env("TERM", "xterm-256color").stdin(pty.slave.try_clone()?).stdout(pty.slave.try_clone()?).stderr(pty.slave);
    unsafe {
        c.pre_exec(|| {
            nix::unistd::setsid()?;
            match libc::ioctl(0, libc::TIOCSCTTY as _, 0) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        });
    }
    let mut child = tokio::process::Command::from(c).kill_on_drop(true).spawn()?;
    let file = |fd: OwnedFd| tokio::fs::File::from_std(fd.into());
    let (mut out, mut input) = (file(pty.master.try_clone()?), file(pty.master.try_clone()?));
    let mut buf = vec![0; 16 << 10];
    loop {
        tokio::select! {
            n = out.read(&mut buf) => match n {
                Ok(n @ 1..) => s.send(Message::Binary(buf[..n].to_vec().into())).await?,
                _ => break,
            },
            m = s.recv() => match m {
                Some(Ok(Message::Binary(b))) => {
                    input.write_all(&b).await?;
                    input.flush().await?;
                }
                Some(Ok(Message::Text(t))) => {
                    if let Some((r, c)) = t.split_once(',').and_then(|(r, c)| Some((r.parse().ok()?, c.parse().ok()?))) {
                        let w = libc::winsize { ws_row: r, ws_col: c, ws_xpixel: 0, ws_ypixel: 0 };
                        unsafe { libc::ioctl(pty.master.as_raw_fd(), libc::TIOCSWINSZ as _, &w) };
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                _ => {}
            },
        }
    }
    let _ = child.kill().await;
    Ok(())
}
