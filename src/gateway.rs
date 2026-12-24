//! MCP plugins: lets a sandbox use tools of external MCP servers, without
//! network access to them and without ever seeing their credentials.
//!
//! The guest talks plain HTTP to `mcp.internal/PLUGIN`. The daemon answers that
//! itself: it checks the message, adds the login and makes the real request.
//! Everything from the guest is hostile input, so messages are parsed and
//! written anew, and only what is listed here gets through.

use crate::config::Sandbox;
use anyhow::{anyhow, bail, ensure, Context, Result};
use http_body_util::{combinators::BoxBody, BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE, HOST as HOST_HEADER};
use hyper::{Method, Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use std::{fs, net::IpAddr};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::rustls::{pki_types::ServerName, ClientConfig, RootCertStore};

/// The guest's name for the gateway, on port 80.
pub const HOST: &str = "mcp.internal";
const SESSION: HeaderName = HeaderName::from_static("mcp-session-id");
const VERSION: HeaderName = HeaderName::from_static("mcp-protocol-version");
const MAX_REQUEST: usize = 4 << 20;
const MAX_LIST: usize = 8 << 20;
/// Tools may be slow, but nothing should hang forever.
const ANSWER: Duration = Duration::from_secs(600);

type Body = BoxBody<Bytes, hyper::Error>;

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Plugin {
    url: String,
    /// Environment variable with the token, read where the sandbox was started.
    token_env: Option<String>,
    /// File with the token; `~/` and paths next to the plugin work.
    token_file: Option<String>,
    /// Send the token in this header instead of as a bearer token.
    header: Option<String>,
    #[serde(default)]
    pub tools: Vec<String>,
}

fn dir() -> Result<PathBuf> {
    Ok(crate::profile::config_dir()?.join("mcp"))
}

impl Plugin {
    pub fn load(name: &str) -> Result<Plugin> {
        crate::config::valid_name(name).map_err(|_| anyhow!("invalid plugin name {name:?}"))?;
        let p = dir()?.join(format!("{name}.toml"));
        let text = fs::read_to_string(&p).with_context(|| format!("no MCP plugin {name:?}: reading {}", p.display()))?;
        let p = toml::from_str::<Plugin>(&text).map_err(anyhow::Error::from).and_then(|p| p.target().map(|_| p)).with_context(|| format!("in MCP plugin {name}"))?;
        Ok(p)
    }

    /// Where to connect: TLS or not, host, port and address.
    fn target(&self) -> Result<(bool, String, u16, Uri)> {
        ensure!(self.token_env.is_none() || self.token_file.is_none(), "use either token_env or token_file");
        let u: Uri = self.url.parse().context("invalid url")?;
        let a = u.authority().context("the url has no host")?;
        ensure!(!a.as_str().contains('@'), "the url must not contain a login; use token_env or token_file");
        let host = a.host().trim_matches(['[', ']']).to_string();
        let tls = match u.scheme_str() {
            Some("https") => true,
            Some("http") if host == "localhost" || host.parse::<IpAddr>().is_ok_and(|i| i.is_loopback()) => false,
            _ => bail!("the url must start with https://, or be http:// on this machine"),
        };
        let port = a.port_u16().unwrap_or(if tls { 443 } else { 80 });
        Ok((tls, host, port, u))
    }

    fn login(&self) -> Result<Option<(HeaderName, HeaderValue)>> {
        let token = match (&self.token_env, &self.token_file) {
            (Some(v), _) => std::env::var(v).map_err(|_| anyhow!("{v} is not set where the sandbox was started"))?,
            (_, Some(f)) => {
                let p = match f.strip_prefix("~/") {
                    Some(r) => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(r),
                    None => dir()?.join(f),
                };
                fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?
            }
            _ => return Ok(None),
        };
        let token = token.trim();
        ensure!(!token.is_empty(), "the token is empty");
        let (name, value) = match &self.header {
            Some(h) => (h.parse().context("invalid header name")?, token.to_string()),
            None => (AUTHORIZATION, format!("Bearer {token}")),
        };
        // The error must not contain the token.
        let mut value = HeaderValue::from_str(&value).map_err(|_| anyhow!("the token contains invalid characters"))?;
        value.set_sensitive(true);
        Ok(Some((name, value)))
    }

    /// One request. Redirects are never followed: they would take the login elsewhere.
    async fn send(&self, method: Method, body: Vec<u8>, pass: &HeaderMap) -> Result<Response<Incoming>> {
        let (tls, host, port, uri) = self.target()?;
        let mut r = Request::builder().method(method).uri(uri.path_and_query().map_or("/", |p| p.as_str()))
            .header(HOST_HEADER, uri.authority().unwrap().as_str())
            .header(CONTENT_TYPE, "application/json").header(ACCEPT, "application/json, text/event-stream")
            .header("user-agent", "boxvm");
        for h in [SESSION, VERSION] {
            if let Some(v) = pass.get(&h) {
                r = r.header(h, v);
            }
        }
        if let Some((k, v)) = self.login()? {
            r = r.header(k, v);
        }
        let r = r.body(Full::new(Bytes::from(body)))?;
        let tcp = timeout(Duration::from_secs(10), TcpStream::connect((host.as_str(), port))).await.context("connecting took too long")?.with_context(|| format!("connecting to {host}"))?;
        let _ = tcp.set_nodelay(true);
        if tls {
            let name = ServerName::try_from(host.clone()).context("invalid host name")?;
            let s = timeout(Duration::from_secs(10), tokio_rustls::TlsConnector::from(tls_config()?).connect(name, tcp)).await.context("TLS took too long")?.with_context(|| format!("TLS with {host}"))?;
            exchange(s, r).await
        } else {
            exchange(tcp, r).await
        }
    }
}

async fn exchange(s: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, r: Request<Full<Bytes>>) -> Result<Response<Incoming>> {
    let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(s)).await?;
    tokio::spawn(conn); // ends when the response has been read or dropped
    timeout(ANSWER, tx.send_request(r)).await.context("the server did not answer in time")?.context("sending the request")
}

/// Trusts what this machine trusts, so that a company's own CA works.
fn tls_config() -> Result<Arc<ClientConfig>> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if let Some(c) = CONFIG.get() {
        return Ok(c.clone());
    }
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    ensure!(!roots.is_empty(), "this machine has no CA certificates");
    // Deprecated because it has no post-quantum key exchange. The alternative, aws-lc,
    // needs a C compiler for musl wherever boxvm is built.
    #[allow(deprecated)]
    let crypto = tokio_rustls::rustls::crypto::ring::default_provider();
    let c = ClientConfig::builder_with_provider(Arc::new(crypto))
        .with_safe_default_protocol_versions()?.with_root_certificates(roots).with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(c)).clone())
}

/// What to do with a message from the guest.
#[derive(Debug, PartialEq)]
enum Check {
    /// Pass it on. The tool, if it is a call.
    Pass(Option<String>),
    /// A tool or method that is not allowed.
    Refuse(String),
    /// Nothing the server has to know.
    Ignore,
}

fn check(msg: &mut Value, tools: &[String]) -> Result<Check> {
    let o = msg.as_object_mut().context("expected one JSON-RPC message")?;
    // An answer to a request of the server. We announce no abilities, so there is none.
    let Some(method) = o.get("method") else { return Ok(Check::Ignore) };
    let method = method.as_str().context("invalid method")?.to_string();
    Ok(match method.as_str() {
        "tools/call" => {
            let tool = o.get("params").and_then(|p| p.get("name")).and_then(|n| n.as_str()).context("the tool has no name")?;
            if tools.iter().any(|t| t == tool) { Check::Pass(Some(tool.into())) } else { Check::Refuse(tool.into()) }
        }
        "initialize" => {
            // Keeps the server from asking the agent for things, such as model output.
            if let Some(p) = o.get_mut("params").and_then(|p| p.as_object_mut()) {
                p.insert("capabilities".into(), json!({}));
            }
            Check::Pass(None)
        }
        "ping" | "tools/list" | "notifications/initialized" | "notifications/cancelled" => Check::Pass(None),
        m if m.starts_with("notifications/") => Check::Ignore,
        m => Check::Refuse(m.into()),
    })
}

/// Remove what the guest may not use from an answer. Only for clarity: `check` enforces it.
fn trim(method: &str, answer: &mut Value, tools: &[String]) {
    let Some(r) = answer.get_mut("result").and_then(|r| r.as_object_mut()) else { return };
    if method == "initialize" {
        r.insert("capabilities".into(), json!({"tools": {}}));
    } else if let Some(l) = r.get_mut("tools").and_then(|t| t.as_array_mut()) {
        l.retain(|t| t["name"].as_str().is_some_and(|n| tools.iter().any(|x| x == n)));
    }
}

/// Take complete events off the front of an event stream, and return the answer if it is among them.
fn find_event(buf: &mut Vec<u8>, id: &Value) -> Option<Value> {
    loop {
        let end = (0..buf.len()).find_map(|i| [&b"\n\n"[..], b"\r\n\r\n"].iter().find(|s| buf[i..].starts_with(s)).map(|s| i + s.len()))?;
        let event: Vec<u8> = buf.drain(..end).collect();
        let event = String::from_utf8_lossy(&event);
        let data: Vec<_> = event.lines().filter_map(|l| l.strip_prefix("data:")).map(|d| d.strip_prefix(' ').unwrap_or(d)).collect();
        if let Ok(v) = serde_json::from_str::<Value>(&data.join("\n")) {
            if v.get("id") == Some(id) && v.get("method").is_none() {
                return Some(v);
            }
        }
    }
}

/// Read the answer to request `id`, from either kind of response.
async fn answer(r: Response<Incoming>, id: &Value) -> Result<Value> {
    let events = r.headers().get(CONTENT_TYPE).and_then(|c| c.to_str().ok()).is_some_and(|c| c.starts_with("text/event-stream"));
    let mut body = Limited::new(r.into_body(), MAX_LIST);
    let read = async {
        let mut buf = vec![];
        while let Some(f) = body.frame().await {
            if let Ok(d) = f.map_err(|e| anyhow!("reading the answer: {e}"))?.into_data() {
                buf.extend_from_slice(&d);
            }
            if events {
                if let Some(v) = find_event(&mut buf, id) {
                    return Ok(v);
                }
            }
        }
        ensure!(!events, "the server sent no answer");
        serde_json::from_slice(&buf).context("the answer is not JSON")
    };
    timeout(Duration::from_secs(60), read).await.context("the answer took too long")?
}

fn reply(status: StatusCode, v: &Value) -> Response<Body> {
    let text = match v {
        Value::Null => String::new(),
        v => v.to_string(),
    };
    let mut r = Response::new(Full::new(Bytes::from(text)).map_err(|e| match e {}).boxed());
    *r.status_mut() = status;
    r.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    r
}

fn problem(status: StatusCode, text: &str) -> Response<Body> {
    reply(status, &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32000, "message": format!("boxvm: {text}")}}))
}

/// Answer one request of a guest. `log` gets the plugin, the tool or method, and why it failed.
pub async fn handle(sandbox: &str, r: Request<Incoming>, log: impl Fn(&str, &str, bool, Option<&str>)) -> Response<Body> {
    let name: String = r.uri().path().trim_matches('/').chars().take(40).collect();
    // Read again for every request, so that changes apply at once.
    let enabled = Sandbox::load(sandbox).is_ok_and(|s| s.mcp.contains(&name));
    if !enabled {
        log(&name, "", false, Some("the plugin is not enabled for this sandbox"));
        return problem(StatusCode::NOT_FOUND, "this MCP plugin is not enabled for this sandbox");
    }
    let plugin = match Plugin::load(&name) {
        Ok(p) => p,
        Err(e) => {
            log(&name, "", false, Some(&format!("{e:#}")));
            return problem(StatusCode::BAD_GATEWAY, "the plugin is not set up correctly; see `boxvm mcps SANDBOX log`");
        }
    };
    let (head, body) = r.into_parts();
    let mut method = String::new();
    let mut tool = None;
    let mut id = Value::Null;
    let mut bytes = vec![];
    match head.method {
        // Ends a session.
        Method::DELETE => {}
        Method::POST => {
            let Ok(b) = Limited::new(body, MAX_REQUEST).collect().await else { return problem(StatusCode::PAYLOAD_TOO_LARGE, "the message is too large") };
            let Ok(mut msg) = serde_json::from_slice::<Value>(&b.to_bytes()) else { return problem(StatusCode::BAD_REQUEST, "invalid JSON") };
            let verdict = match check(&mut msg, &plugin.tools) {
                Ok(v) => v,
                Err(e) => return problem(StatusCode::BAD_REQUEST, &e.to_string()),
            };
            method = msg["method"].as_str().unwrap_or("").into();
            id = msg["id"].clone();
            match verdict {
                Check::Ignore => return reply(StatusCode::ACCEPTED, &Value::Null),
                Check::Refuse(what) => {
                    let short: String = what.chars().take(128).collect();
                    // Clients try other methods all the time, which means nothing.
                    if method == "tools/call" {
                        log(&name, &short, false, Some("not in the list of tools"));
                    }
                    return if id.is_null() {
                        reply(StatusCode::ACCEPTED, &Value::Null)
                    } else if method == "tools/call" {
                        let text = format!("boxvm: the tool {short:?} is not allowed. The user can add it to `tools` in ~/.config/boxvm/mcp/{name}.toml");
                        reply(StatusCode::OK, &json!({"jsonrpc": "2.0", "id": id, "result": {"isError": true, "content": [{"type": "text", "text": text}]}}))
                    } else {
                        reply(StatusCode::OK, &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "boxvm: only tools are supported"}}))
                    };
                }
                Check::Pass(t) => tool = t,
            }
            bytes = msg.to_string().into_bytes();
        }
        _ => return reply(StatusCode::METHOD_NOT_ALLOWED, &Value::Null),
    }
    let what = tool.as_deref().unwrap_or(&method);
    let failed = |e: String| {
        log(&name, what, true, Some(&e));
        problem(StatusCode::BAD_GATEWAY, "the MCP server could not be used; see `boxvm mcps SANDBOX log`")
    };
    let up = match plugin.send(head.method, bytes, &head.headers).await {
        Ok(r) => r,
        Err(e) => return failed(format!("{e:#}")),
    };
    let status = up.status();
    // Details would only confuse the guest: it cannot sign in or follow a redirect.
    if status.is_redirection() || [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN].contains(&status) {
        return failed(match status.is_redirection() {
            true => format!("the server answered {status}; use the final url"),
            false => format!("the server refused the login: {status}"),
        });
    }
    if tool.is_some() {
        log(&name, what, true, (!status.is_success()).then(|| format!("the server answered {status}")).as_deref());
    }
    let session = up.headers().get(SESSION).cloned();
    let mut out = if status.is_success() && !id.is_null() && ["initialize", "tools/list"].contains(&method.as_str()) {
        match answer(up, &id).await {
            Ok(mut v) => {
                trim(&method, &mut v, &plugin.tools);
                reply(status, &v)
            }
            Err(e) => return failed(format!("{e:#}")),
        }
    } else {
        let kind = up.headers().get(CONTENT_TYPE).cloned();
        let mut r = Response::new(up.into_body().boxed());
        *r.status_mut() = status;
        r.headers_mut().extend(kind.map(|k| (CONTENT_TYPE, k)));
        r
    };
    out.headers_mut().extend(session.map(|s| (SESSION, s)));
    out
}

/// Ask a server for its tools, so that you can choose some.
#[tokio::main(flavor = "current_thread")]
pub async fn list_tools(name: &str) -> Result<()> {
    let p = Plugin::load(name)?;
    let mut headers = HeaderMap::new();
    let ask = async |headers: &mut HeaderMap, id: u32, method: &str, params: Value| -> Result<Value> {
        let r = p.send(Method::POST, json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string().into_bytes(), headers).await?;
        ensure!(r.status().is_success(), "the server answered {}", r.status());
        headers.extend(r.headers().get(SESSION).cloned().map(|s| (SESSION, s)));
        let mut v = answer(r, &id.into()).await?;
        ensure!(v.get("error").is_none(), "the server answered {}", v["error"]);
        Ok(v["result"].take())
    };
    let v = ask(&mut headers, 1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "boxvm", "version": env!("CARGO_PKG_VERSION")}})).await?;
    headers.insert(VERSION, v["protocolVersion"].as_str().unwrap_or("2025-06-18").parse()?);
    p.send(Method::POST, json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string().into_bytes(), &headers).await?;
    let mut params = json!({});
    for page in 2..100 {
        let v = ask(&mut headers, page, "tools/list", params).await?;
        for t in v["tools"].as_array().into_iter().flatten() {
            let n = t["name"].as_str().unwrap_or("");
            let about: String = t["description"].as_str().unwrap_or("").lines().next().unwrap_or("").chars().take(90).collect();
            println!("{:<9} {:<32} {}", if p.tools.iter().any(|x| x == n) { "allowed" } else { "-" }, plain(n), plain(&about));
        }
        match v["nextCursor"].as_str() {
            Some(c) => params = json!({"cursor": c}),
            None => break,
        }
    }
    if headers.contains_key(SESSION) {
        let _ = p.send(Method::DELETE, vec![], &headers).await;
    }
    Ok(())
}

/// Text from a server, without control characters that could confuse the terminal.
fn plain(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

pub fn list(as_json: bool) -> Result<()> {
    let d = dir()?;
    let mut names: Vec<String> = fs::read_dir(&d).into_iter().flatten().flatten()
        .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".toml")?.to_string())).collect();
    names.sort();
    if as_json {
        let all: Vec<_> = names.iter().map(|n| match Plugin::load(n) {
            Ok(p) => json!({"name": n, "url": p.url, "tools": p.tools}),
            Err(e) => json!({"name": n, "error": format!("{e:#}")}),
        }).collect();
        println!("{}", json!(all));
        return Ok(());
    }
    if names.is_empty() {
        eprintln!("No MCP plugins yet. Describe one in {}/NAME.toml", d.display());
    }
    for n in names {
        match Plugin::load(&n) {
            Ok(p) => println!("{n:<16} {}  {}", p.url, if p.tools.is_empty() { "no tools allowed".into() } else { p.tools.join(" ") }),
            Err(e) => println!("{n:<16} error: {e:#}"),
        }
    }
    Ok(())
}

/// Settings for Claude Code in the sandbox.
pub fn client_config(plugins: &[String]) -> String {
    let servers: serde_json::Map<_, _> = plugins.iter().map(|p| (p.clone(), json!({"type": "http", "url": format!("http://{HOST}/{p}")}))).collect();
    json!({"mcpServers": servers}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> Result<Check> {
        check(&mut serde_json::from_str(text).unwrap(), &["read".into()])
    }

    #[test]
    fn only_listed_tools_pass() {
        assert_eq!(run(r#"{"id":1,"method":"tools/call","params":{"name":"read"}}"#).unwrap(), Check::Pass(Some("read".into())));
        for t in ["write", "Read", "read ", ""] {
            assert_eq!(run(&json!({"id": 1, "method": "tools/call", "params": {"name": t}}).to_string()).unwrap(), Check::Refuse(t.into()));
        }
        // The last of two equal keys counts, and only that one is passed on.
        let mut v = serde_json::from_str(r#"{"method":"tools/call","params":{"name":"write","name":"read"}}"#).unwrap();
        assert_eq!(check(&mut v, &["read".into()]).unwrap(), Check::Pass(Some("read".into())));
        assert!(!v.to_string().contains("write"));
        for m in ["resources/read", "prompts/get", "sampling/createMessage", "tools/call2"] {
            assert_eq!(run(&json!({"id": 1, "method": m}).to_string()).unwrap(), Check::Refuse(m.into()));
        }
        assert_eq!(run(r#"{"id":1,"result":{}}"#).unwrap(), Check::Ignore);
        for bad in [r#"[{"method":"tools/call","params":{"name":"write"}}]"#, r#"{"method":"tools/call"}"#, r#"{"method":["tools/call"]}"#, "1"] {
            assert!(run(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn urls() {
        let t = |u: &str| toml::from_str::<Plugin>(&format!("url = {u:?}")).unwrap().target().map(|t| (t.0, t.1, t.2));
        assert_eq!(t("https://a.com/mcp").unwrap(), (true, "a.com".into(), 443));
        assert_eq!(t("http://[::1]:8080/").unwrap(), (false, "::1".into(), 8080));
        for bad in ["http://a.com/", "https://u:p@a.com/", "ftp://a.com", "/mcp", "http://localhost.evil.com/"] {
            assert!(t(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn events() {
        let mut b = b": hi\n\ndata: {\"method\":\"x\",\"id\":1}\n\nevent: message\r\ndata: {\"id\":1,\r\ndata: \"result\":2}\r\n\r\ndata: {".to_vec();
        assert_eq!(find_event(&mut b, &json!(1)).unwrap()["result"], 2);
        assert_eq!(b, b"data: {");
        assert!(find_event(&mut b, &json!(1)).is_none());
    }
}
