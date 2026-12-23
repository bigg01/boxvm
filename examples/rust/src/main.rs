//! Uses the HTTP API.
//!
//!     BOXVM_TOKEN=... boxvm serve
//!     BOXVM_TOKEN=... cargo run

use serde_json::{json, Value};
use std::error::Error;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Api {
    http: ureq::Agent,
    url: String,
    token: String,
}

impl Api {
    fn call(&self, method: &str, path: &str, body: Vec<u8>) -> Result<Value> {
        let request = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}/api{path}", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .body(body)?;
        let mut response = self.http.run(request)?;
        let text = response.body_mut().read_to_string()?;
        if !response.status().is_success() {
            return Err(format!("{method} {path}: {text}").into());
        }
        Ok(serde_json::from_str(&text)?)
    }

    fn run(&self, sandbox: &str, command: &str) -> Result<Value> {
        self.call("POST", &format!("{sandbox}/exec"), json!({"command": ["sh", "-c", command]}).to_string().into())
    }

    fn example(&self, sandbox: &str) -> Result<()> {
        self.call("PUT", &format!("{sandbox}/files?path=/work/hello.sh"), b"echo Hello from $(uname -sr)\n".to_vec())?;
        let hello = self.run(sandbox, "sh /work/hello.sh")?;
        if hello["code"] != 0 {
            return Err(format!("command failed: {}", hello["stderr"]).into());
        }
        println!("{}", hello["stdout"].as_str().unwrap_or_default().trim());

        self.run(sandbox, "wget -T5 -qO- https://example.com; wget -T5 -qO- https://example.org")?;
        for entry in self.call("GET", &format!("{sandbox}/net/log"), vec![])?.as_array().into_iter().flatten() {
            println!("{} {}", entry["verdict"].as_str().unwrap_or("?"), entry["host"].as_str().unwrap_or("?"));
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    let api = Api {
        http: ureq::Agent::config_builder().http_status_as_error(false).build().into(),
        url: std::env::var("BOXVM_URL").unwrap_or("http://127.0.0.1:7777".into()),
        token: std::env::var("BOXVM_TOKEN")?,
    };
    let name = format!("rust-example-{}", std::process::id());
    let spec = json!({"name": name, "image": "docker.io/library/alpine:3.22", "memory": "512M", "allow": ["example.com:443"]});
    api.call("POST", "/sandboxes", spec.to_string().into())?;
    let sandbox = format!("/sandboxes/{name}");
    let result = api.example(&sandbox);
    api.call("DELETE", &sandbox, vec![])?; // also when the example failed
    result
}
