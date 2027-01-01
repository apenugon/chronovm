//! Pure-Rust ChronoVM provider matching `trycua/cua`'s `cua_sandbox_core::Provider`
//! contract (`name`, `capabilities`, `check_configured`, `create`, `get`, `list`,
//! `delete`, `endpoint`, `suspend`, `resume`, `keep_alive`) plus live Merkle CoW
//! `checkpoint()` and `exec()` for bare-metal AMD Zen 5 Linux 6.12 KVM computer-use swarms.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const DEFAULT_API_URL: &str = "https://chronovm.com";
pub const CHRONOVM_ENV: &str = "CHRONOVM_API_KEY";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Starting,
    Running,
    Suspended,
    Stopped,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    pub supports_suspend: bool,
    pub supports_resume: bool,
    pub supports_snapshots: bool,
    pub supports_live_scale: bool,
    pub max_vcpus: u32,
    pub max_mem_mib: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderCreate {
    pub image: String,
    pub vcpus: u32,
    pub mem_mib: u32,
    pub template: Option<String>,
    pub ports: Vec<u16>,
    pub env: BTreeMap<String, String>,
}

impl Default for ProviderCreate {
    fn default() -> Self {
        Self {
            image: "ubuntu-24.04".to_owned(),
            vcpus: 4,
            mem_mib: 2048,
            template: None,
            ports: vec![8000],
            env: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceEndpoint {
    pub port: u16,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderInstance {
    pub id: String,
    pub provider: String,
    pub status: Status,
    pub endpoints: Vec<ServiceEndpoint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    NotConfigured(String),
    NotFound(String),
    Http { status: u16, message: String },
    Transport(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured(msg) => write!(f, "ChronoVM not configured: {msg}"),
            Self::NotFound(id) => write!(f, "ChronoVM sandbox not found: {id}"),
            Self::Http { status, message } => write!(f, "ChronoVM HTTP {status}: {message}"),
            Self::Transport(msg) => write!(f, "ChronoVM transport error: {msg}"),
        }
    }
}

impl std::error::Error for ProviderError {}

pub type Result<T> = std::result::Result<T, ProviderError>;

/// ChronoVM configuration matching `DaytonaConfig` / `E2bConfig` in `cua-contrib`.
#[derive(Clone)]
pub struct ChronoVmConfig {
    pub api_key: Option<String>,
    pub api_url: String,
    pub timeout: Duration,
}

impl fmt::Debug for ChronoVmConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChronoVmConfig")
            .field("api_key", &self.api_key.as_ref().map(|_| "<set>"))
            .field("api_url", &self.api_url)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl ChronoVmConfig {
    pub fn from_env() -> Self {
        Self {
            api_key: std::env::var(CHRONOVM_ENV)
                .ok()
                .filter(|v| !v.trim().is_empty()),
            api_url: std::env::var("CHRONOVM_BASE_URL")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_API_URL.to_owned())
                .trim_end_matches('/')
                .to_owned(),
            timeout: Duration::from_secs(60),
        }
    }
}

/// Pure-Rust ChronoVM provider implementing `trycua/cua`'s `Provider` lifecycle.
pub struct ChronoVmProvider {
    config: ChronoVmConfig,
    client: Client,
}

impl ChronoVmProvider {
    pub fn new(config: ChronoVmConfig) -> Self {
        let client = Client::builder()
            .user_agent("cua-contrib-chronovm/0.1.0")
            .timeout(config.timeout)
            .build()
            .expect("initialize reqwest client");
        Self { config, client }
    }

    pub fn from_env() -> Self {
        Self::new(ChronoVmConfig::from_env())
    }

    pub fn name(&self) -> &'static str {
        "chronovm"
    }

    pub fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            supports_suspend: true,
            supports_resume: true,
            supports_snapshots: true,
            supports_live_scale: true,
            max_vcpus: 32,
            max_mem_mib: 65_536,
        }
    }

    pub fn check_configured(&self) -> Result<()> {
        self.api_key().map(|_| ())
    }

    fn api_key(&self) -> Result<&str> {
        self.config
            .api_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| {
                ProviderError::NotConfigured(
                    "Set CHRONOVM_API_KEY. Claim a free $5 hobby key at \
                     https://chronovm.com/studio?tab=billing&mode=register&utm_source=cua_contrib_chronovm"
                        .to_owned(),
                )
            })
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
        let key = self.api_key()?;
        let url = format!("{}{}", self.config.api_url, path);
        let mut req = self.client.request(method, &url).bearer_auth(key);
        if let Some(payload) = body {
            req = req.json(&payload);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| ProviderError::Transport(e.to_string()))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| ProviderError::Transport(e.to_string()))?;
        if status.as_u16() == 404 {
            return Err(ProviderError::NotFound(path.to_owned()));
        }
        if !status.is_success() {
            return Err(ProviderError::Http {
                status: status.as_u16(),
                message: text,
            });
        }
        if text.trim().is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_str(&text)
            .map_err(|e| ProviderError::Transport(format!("invalid JSON: {e}")))
    }

    fn parse_status(raw: Option<&str>) -> Status {
        match raw.unwrap_or("").to_ascii_lowercase().as_str() {
            "running" => Status::Running,
            "starting" => Status::Starting,
            "sleeping" | "paused" | "suspended" => Status::Suspended,
            "stopped" | "terminated" => Status::Stopped,
            _ => Status::Unknown,
        }
    }

    fn build_endpoints(&self, vm_id: &str, ports: &[u16]) -> Vec<ServiceEndpoint> {
        ports
            .iter()
            .map(|&port| ServiceEndpoint {
                port,
                url: format!("{}/edge/app/{port}-{vm_id}/", self.config.api_url),
            })
            .collect()
    }

    pub async fn create(&self, spec: &ProviderCreate) -> Result<ProviderInstance> {
        let mut payload = json!({
            "vcpus": spec.vcpus.clamp(1, 32),
            "mem_mib": spec.mem_mib.clamp(256, 65_536),
        });
        if let Some(ref tpl) = spec.template {
            payload["template"] = json!(tpl);
        } else {
            payload["image"] = json!(spec.image);
        }
        let data = self
            .call(reqwest::Method::POST, "/edge/v1/sandboxes", Some(payload))
            .await?;
        let vm_id = data
            .get("vm_id")
            .or_else(|| data.get("sandbox_id"))
            .or_else(|| data.get("id"))
            .and_then(Value::as_str)
            .ok_or_else(|| ProviderError::Transport(format!("missing vm_id in {data}")))?
            .to_owned();
        Ok(ProviderInstance {
            endpoints: self.build_endpoints(&vm_id, &spec.ports),
            id: vm_id,
            provider: self.name().to_owned(),
            status: Status::Running,
        })
    }

    pub async fn get(&self, id: &str) -> Result<ProviderInstance> {
        let data = self
            .call(reqwest::Method::GET, &format!("/edge/v1/sandboxes/{id}"), None)
            .await?;
        Ok(ProviderInstance {
            id: id.to_owned(),
            provider: self.name().to_owned(),
            status: Self::parse_status(data.get("status").and_then(Value::as_str)),
            endpoints: vec![],
        })
    }

    pub async fn list(&self) -> Result<Vec<ProviderInstance>> {
        let data = self
            .call(reqwest::Method::GET, "/edge/v1/sandboxes", None)
            .await?;
        let arr = data
            .get("sandboxes")
            .or_else(|| data.get("items"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(arr
            .into_iter()
            .filter_map(|item| {
                let raw_id = item
                    .get("vm_id")
                    .or_else(|| item.get("sandbox_id"))
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)?;
                let id = raw_id.rsplit("--").next().unwrap_or(raw_id).to_owned();
                Some(ProviderInstance {
                    id,
                    provider: self.name().to_owned(),
                    status: Self::parse_status(item.get("status").and_then(Value::as_str)),
                    endpoints: vec![],
                })
            })
            .collect())
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        match self
            .call(reqwest::Method::DELETE, &format!("/edge/v1/sandboxes/{id}"), None)
            .await
        {
            Ok(_) | Err(ProviderError::NotFound(_)) => Ok(()),
            Err(err) => Err(err),
        }
    }

    pub fn endpoint(&self, instance: &ProviderInstance, port: u16) -> Result<ServiceEndpoint> {
        if let Some(ep) = instance.endpoints.iter().find(|e| e.port == port) {
            return Ok(ep.clone());
        }
        Ok(ServiceEndpoint {
            port,
            url: format!("{}/edge/app/{port}-{}/", self.config.api_url, instance.id),
        })
    }

    /// Suspend microVM to `$0/hr` idle via Merkle checkpoint (`/sleep`).
    pub async fn suspend(&self, id: &str) -> Result<()> {
        let _ = self
            .call(
                reqwest::Method::POST,
                &format!("/edge/v1/sandboxes/{id}/sleep"),
                Some(json!({})),
            )
            .await?;
        Ok(())
    }

    /// Resume a suspended microVM (`/wake`).
    pub async fn resume(&self, id: &str) -> Result<ProviderInstance> {
        let _ = self
            .call(
                reqwest::Method::POST,
                &format!("/edge/v1/sandboxes/{id}/wake"),
                Some(json!({})),
            )
            .await?;
        Ok(ProviderInstance {
            id: id.to_owned(),
            provider: self.name().to_owned(),
            status: Status::Running,
            endpoints: vec![],
        })
    }

    pub async fn keep_alive(&self, id: &str, _duration: Duration) -> Result<()> {
        let _ = self.exec(id, "true").await?;
        Ok(())
    }

    pub async fn exec(&self, id: &str, command: &str) -> Result<String> {
        let data = self
            .call(
                reqwest::Method::POST,
                &format!("/edge/v1/sandboxes/{id}/exec"),
                Some(json!({ "command": command })),
            )
            .await?;
        let out = data
            .get("daemon")
            .and_then(|d| d.get("clean_stdout"))
            .and_then(Value::as_str)
            .or_else(|| data.get("stdout").and_then(Value::as_str))
            .unwrap_or_default()
            .to_owned();
        Ok(out)
    }

    pub async fn checkpoint(&self, id: &str, name: &str) -> Result<String> {
        let data = self
            .call(
                reqwest::Method::POST,
                &format!("/edge/v1/sandboxes/{id}/checkpoint"),
                Some(json!({ "name": name })),
            )
            .await?;
        let daemon = data.get("daemon");
        for cand in [
            data.get("checkpoint_id"),
            data.get("ckpt_id"),
            daemon.and_then(|d| d.get("checkpoint_id")),
            daemon.and_then(|d| d.get("ckpt_id")),
            daemon.and_then(|d| d.get("ckpt")),
            data.get("name"),
        ] {
            if let Some(s) = cand.and_then(Value::as_str).filter(|s| !s.is_empty()) {
                return Ok(s.to_owned());
            }
        }
        Ok(name.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_and_endpoint_urls_are_well_formed() {
        let prov = ChronoVmProvider::new(ChronoVmConfig {
            api_key: None,
            api_url: DEFAULT_API_URL.to_owned(),
            timeout: Duration::from_secs(30),
        });
        assert_eq!(prov.name(), "chronovm");
        assert!(prov.capabilities().supports_suspend);
        assert_eq!(prov.capabilities().max_vcpus, 32);
        assert!(matches!(prov.check_configured(), Err(ProviderError::NotConfigured(_))));

        let inst = ProviderInstance {
            id: "sbx-demo".to_owned(),
            provider: "chronovm".to_owned(),
            status: Status::Running,
            endpoints: vec![],
        };
        let ep = prov.endpoint(&inst, 8000).unwrap();
        assert_eq!(ep.url, "https://chronovm.com/edge/app/8000-sbx-demo/");
    }

    #[tokio::test]
    #[ignore = "requires live CHRONOVM_API_KEY"]
    async fn live_e2e_cua_provider_lifecycle() {
        let prov = ChronoVmProvider::from_env();
        prov.check_configured().expect("CHRONOVM_API_KEY required");
        let inst = prov
            .create(&ProviderCreate {
                image: "ubuntu-24.04".to_owned(),
                vcpus: 4,
                mem_mib: 2048,
                template: None,
                ports: vec![8000],
                env: BTreeMap::new(),
            })
            .await
            .expect("create failed");
        let result = async {
            let ep = prov.endpoint(&inst, 8000)?;
            assert!(ep.url.contains(&inst.id));
            let out = prov.exec(&inst.id, "uname -r && nproc").await?;
            assert!(out.contains("6.12"), "unexpected kernel: {out}");
            let ckpt = prov.checkpoint(&inst.id, "cua-live-ckpt").await?;
            prov.suspend(&inst.id).await?;
            let resumed = prov.resume(&inst.id).await?;
            assert_eq!(resumed.status, Status::Running);
            prov.keep_alive(&inst.id, Duration::from_secs(60)).await?;
            Ok::<String, ProviderError>(format!("id={} ckpt={ckpt} out={}", inst.id, out.trim().replace('\n', " ")))
        }
        .await;
        let _ = prov.delete(&inst.id).await;
        let summary = result.expect("live E2E failed");
        println!("CUA_CONTRIB_LIVE_E2E_PASS {summary}");
    }
}
