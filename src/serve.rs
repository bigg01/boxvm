//! Web UI and HTTP API. Whoever holds the token can create sandboxes with
//! arbitrary mounts, so every API call requires it, also on localhost: any web
//! page the user visits can send requests there.

use crate::ops::{CreateReq, Exec, Ops};
use crate::place::Place;
use anyhow::{Context, Result};
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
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
            .route("/sandboxes/{name}/idle", post(idle))
            .route("/sandboxes/{name}/resize", post(resize))
            .route("/sandboxes/{name}/stats", get(stats))
            .route("/stats", get(all_stats))
            .route("/sandboxes/{name}/net/log", get(net_log))
            .route("/sandboxes/{name}/export", get(export))
            .route("/sandboxes/{name}/exec", post(exec))
            .route("/sandboxes/{name}/files", get(read_file).put(write_file))
            .route("/info", get(info))
            .route("/hosts", get(hosts).post(add_host))
            .route("/hosts/{name}", axum::routing::delete(remove_host))
            .route("/hosts/{name}/{action}", post(host_action))
            .route("/providers", get(providers))
            .layer(DefaultBodyLimit::max(crate::ops::FILE_CAP))
            .layer(middleware::from_fn_with_state(app.clone(), auth));
        let file = |kind: &'static str, body: &'static str| get(move || async move { ([(header::CONTENT_TYPE, kind)], body) });
        let router = Router::new()
            .nest("/api", api)
            .route("/ws/{name}", get(terminal)) // authenticates with its first message
            .route("/screen/{name}", get(screen)) // the same
            .route("/healthz", get(|| async { "ok" }))
            .route("/", file("text/html; charset=utf-8", include_str!("../web/index.html")))
            .route("/app.js", file("text/javascript", include_str!("../web/app.js")))
            .route("/style.css", file("text/css", include_str!("../web/style.css")))
            .route("/logo.svg", file("image/svg+xml", include_str!("../assets/logo.svg")))
            .route("/xterm.js", file("text/javascript", include_str!("../web/vendor/xterm.js")))
            .route("/novnc.js", file("text/javascript", include_str!("../web/vendor/novnc.js")))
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

/// The place a request is about: this server's own, or the machine it names.
struct O(Ops);

fn choose(a: &App, host: Option<&str>) -> Result<Ops> {
    match host.filter(|h| !h.is_empty()) {
        None => Ok(a.ops.clone()),
        Some(h) => {
            hosts_allowed(a)?;
            Ok(Ops { cluster: Some(Place::Host(crate::host::Host::load(h)?)) })
        }
    }
}

impl axum::extract::FromRequestParts<Arc<App>> for O {
    type Rejection = Fail;
    async fn from_request_parts(p: &mut axum::http::request::Parts, a: &Arc<App>) -> Result<O, Fail> {
        let h = p.headers.get("x-boxvm-host").map(|v| v.to_str()).transpose()?;
        Ok(O(choose(a, h)?))
    }
}

/// In a cluster there is no home directory to remember machines in.
fn hosts_allowed(a: &App) -> Result<()> {
    anyhow::ensure!(!a.ops.cluster.as_ref().is_some_and(|p| p.is_k8s()), "remote machines are not available on a server that uses Kubernetes");
    Ok(())
}

/// Runs `boxvm host ...` and returns its output.
async fn host_cli(a: &App, args: &[&str]) -> Result<String> {
    hosts_allowed(a)?;
    let mut c = tokio::process::Command::new(std::env::current_exe()?);
    let o = c.arg("host").args(args).env_remove("BOXVM_K8S").env_remove("BOXVM_HOST").stdin(std::process::Stdio::null()).output().await?;
    let e = String::from_utf8_lossy(&o.stderr);
    anyhow::ensure!(o.status.success(), "{}", e.trim().lines().last().unwrap_or("failed").trim_start_matches("boxvm: "));
    Ok(String::from_utf8_lossy(&o.stdout).into())
}

async fn hosts(State(a): S) -> R<Value> {
    Ok(Json(serde_json::from_str(&host_cli(&a, &["ls", "--json"]).await?)?))
}
async fn providers(State(a): S) -> R<Value> {
    Ok(Json(serde_json::from_str(&host_cli(&a, &["providers", "--json"]).await?)?))
}

#[derive(Deserialize)]
struct HostReq {
    name: String,
    /// For a new machine.
    provider: Option<String>,
    #[serde(default)]
    options: std::collections::BTreeMap<String, String>,
    /// For an existing one: [user@]address[:port]
    address: Option<String>,
}
/// Takes minutes, so it answers when the work has started; the list shows how it goes.
async fn add_host(State(a): S, Json(r): Json<HostReq>) -> R<Value> {
    crate::config::valid_name(&r.name)?;
    let args: Vec<String> = match (r.provider, r.address) {
        (Some(p), None) => ["create".into(), r.name, format!("--provider={p}"), "--yes".into()].into_iter().chain(r.options.iter().map(|(k, v)| format!("--option={k}={v}"))).collect(),
        (None, Some(t)) => vec!["add".into(), "--".into(), r.name, t],
        _ => return Err(anyhow::anyhow!("give either a provider or an address").into()),
    };
    let work = tokio::spawn(async move { host_cli(&a, &args.iter().map(String::as_str).collect::<Vec<_>>()).await });
    // Mistakes such as a missing option show up at once.
    if let Ok(r) = tokio::time::timeout(Duration::from_secs(3), work).await {
        r??;
    }
    Ok(Json(json!({})))
}
async fn host_action(State(a): S, Path((n, action)): Path<(String, String)>) -> R<Value> {
    crate::config::valid_name(&n)?;
    if !["start", "stop", "setup"].contains(&action.as_str()) {
        return Err(anyhow::anyhow!("unknown action").into());
    }
    host_cli(&a, &[&action, &n]).await?;
    Ok(Json(json!({})))
}
async fn remove_host(State(a): S, Path(n): Path<String>) -> R<Value> {
    crate::config::valid_name(&n)?;
    host_cli(&a, &["rm", "--yes", &n]).await?;
    Ok(Json(json!({})))
}

async fn info(O(ops): O) -> Json<Value> {
    let presets: Vec<_> = crate::preset::all().unwrap_or_default().iter().map(|(n, h)| json!({"name": n, "hosts": h})).collect();
    Json(json!({"version": env!("CARGO_PKG_VERSION"), "author": env!("CARGO_PKG_AUTHORS"), "backend": match &ops.cluster { None => "local", Some(p) if p.is_k8s() => "kubernetes", Some(_) => "host" },
        "default_image": crate::config::DEFAULT_IMAGE, "presets": presets, "profiles": crate::profile::all().unwrap_or_default()}))
}

async fn list(O(ops): O) -> R<Value> {
    Ok(Json(ops.list().await?))
}
async fn create(O(ops): O, Json(r): Json<CreateReq>) -> R<Value> {
    ops.create(&r).await?;
    ops.start(&r.name).await.context("created, but it did not start")?;
    Ok(Json(json!({"name": r.name})))
}
async fn remove(O(ops): O, Path(n): Path<String>) -> R<Value> {
    ops.remove(&n).await?;
    Ok(Json(json!({})))
}
async fn start(O(ops): O, Path(n): Path<String>) -> R<Value> {
    ops.start(&n).await?;
    Ok(Json(json!({})))
}
async fn stop(O(ops): O, Path(n): Path<String>) -> R<Value> {
    ops.stop(&n).await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct NetReq {
    action: String,
    rules: Vec<String>,
}
async fn net(O(ops): O, Path(n): Path<String>, Json(r): Json<NetReq>) -> R<Value> {
    ops.net(&n, &r.action, &r.rules).await?;
    Ok(Json(json!({})))
}
#[derive(Deserialize)]
struct IdleReq {
    timeout: String,
}
async fn idle(O(ops): O, Path(n): Path<String>, Json(r): Json<IdleReq>) -> R<Value> {
    ops.idle(&n, &r.timeout).await?;
    Ok(Json(json!({})))
}
#[derive(Deserialize)]
struct ResizeReq {
    cpus: Option<u32>,
    memory: Option<String>,
    #[serde(default)]
    restart: bool,
}
async fn resize(O(ops): O, Path(n): Path<String>, Json(r): Json<ResizeReq>) -> R<Value> {
    ops.resize(&n, r.cpus, r.memory.as_deref(), r.restart).await?;
    Ok(Json(json!({})))
}
async fn stats(O(ops): O, Path(n): Path<String>) -> R<Value> {
    Ok(Json(ops.stats(Some(&n)).await?[0].take()))
}
async fn all_stats(O(ops): O) -> R<Value> {
    Ok(Json(ops.stats(None).await?))
}
#[derive(Deserialize)]
struct LogQuery {
    #[serde(default)]
    all: bool,
}
async fn net_log(O(ops): O, Path(n): Path<String>, Query(q): Query<LogQuery>) -> R<Vec<Value>> {
    Ok(Json(ops.net_log(&n, q.all).await?))
}
async fn export(O(ops): O, Path(n): Path<String>) -> R<Value> {
    Ok(Json(json!({"config": ops.export(&n).await?})))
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
async fn exec(O(ops): O, Path(n): Path<String>, Json(r): Json<ExecReq>) -> R<crate::ops::Output> {
    if r.command.is_empty() {
        return Err(anyhow::anyhow!("command is empty").into());
    }
    let timeout = r.timeout_seconds.map(Duration::from_secs);
    Ok(Json(ops.exec(&n, Exec { argv: r.command, workdir: r.workdir, user: r.user, env: r.env, stdin: r.stdin.into_bytes(), timeout }).await?))
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
}
async fn read_file(O(ops): O, Path(n): Path<String>, Query(q): Query<FileQuery>) -> Result<Vec<u8>, Fail> {
    Ok(ops.read_file(&n, &q.path).await?)
}
async fn write_file(O(ops): O, Path(n): Path<String>, Query(q): Query<FileQuery>, body: axum::body::Bytes) -> R<Value> {
    ops.write_file(&n, &q.path, &body).await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct WsQuery {
    host: Option<String>,
}
async fn terminal(State(a): S, Path(name): Path<String>, Query(q): Query<WsQuery>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |mut s| async move {
        let r = match admit(&a, &q, &mut s).await {
            Ok(ops) => shell(&ops, &name, &mut s).await,
            Err(e) => Err(e),
        };
        if let Err(e) = r {
            let _ = s.send(Message::Text(format!("{e:#}").into())).await;
        }
        let _ = s.send(Message::Close(None)).await;
    })
}

/// The first message has to be the token.
async fn admit(a: &App, q: &WsQuery, s: &mut WebSocket) -> Result<Ops> {
    let first = tokio::time::timeout(Duration::from_secs(10), s.recv()).await;
    anyhow::ensure!(matches!(&first, Ok(Some(Ok(Message::Text(t)))) if same(t, &a.token)), "wrong or missing token");
    choose(a, q.host.as_deref())
}

/// VNC over the connection. Errors come as the reason for closing it, because
/// the viewer takes every message for a part of the protocol.
async fn screen(State(a): S, Path(name): Path<String>, Query(q): Query<WsQuery>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |mut s| async move {
        let r = match admit(&a, &q, &mut s).await {
            Ok(ops) => vnc(&ops, &name, &mut s).await,
            Err(e) => Err(e),
        };
        let mut reason = r.err().map(|e| format!("{e:#}")).unwrap_or_default();
        while reason.len() > 120 {
            reason.pop();
        }
        let _ = s.send(Message::Close(Some(CloseFrame { code: 1000, reason: reason.into() }))).await;
    })
}

async fn vnc(ops: &Ops, name: &str, s: &mut WebSocket) -> Result<()> {
    crate::config::valid_name(name)?;
    let c = ops.command(&["exec", name, "--", "boxvm-screen"].map(String::from))?;
    let pipe = std::process::Stdio::piped;
    let mut child = tokio::process::Command::from(c).stdin(pipe()).stdout(pipe()).stderr(pipe()).kill_on_drop(true).spawn()?;
    let (mut input, mut out, err) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
    // Reading must go on while a write waits, or both sides could wait for each other.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<axum::body::Bytes>();
    tokio::spawn(async move {
        while let Some(b) = rx.recv().await {
            if input.write_all(&b).await.is_err() || input.flush().await.is_err() {
                break;
            }
        }
    });
    let errors = tokio::spawn(async move {
        let mut t = vec![];
        let _ = err.take(4096).read_to_end(&mut t).await;
        String::from_utf8_lossy(&t).trim().to_string()
    });
    let mut buf = vec![0; 64 << 10];
    loop {
        tokio::select! {
            n = out.read(&mut buf) => match n {
                Ok(n @ 1..) => s.send(Message::Binary(buf[..n].to_vec().into())).await?,
                _ => break,
            },
            m = s.recv() => match m {
                Some(Ok(Message::Binary(b))) => _ = tx.send(b),
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return Ok(()),
                _ => {}
            },
        }
    }
    if !child.wait().await?.success() {
        anyhow::bail!("{}", errors.await?);
    }
    Ok(())
}

/// Text frames from the browser are "rows,cols"; binary frames are keystrokes.
async fn shell(ops: &Ops, name: &str, s: &mut WebSocket) -> Result<()> {
    crate::config::valid_name(name)?;
    let pty = nix::pty::openpty(None, None)?;
    nix::fcntl::fcntl(&pty.master, nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::FD_CLOEXEC))?;
    let mut c = ops.command(&["shell".into(), name.into()])?;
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
