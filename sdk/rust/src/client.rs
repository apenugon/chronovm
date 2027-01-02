//! ChronoVM client.

use std::env;

use reqwest::{Client, Response, StatusCode};

use crate::{
    CheckpointRequest, CheckpointResponse, CreateSandboxRequest, CreateSandboxResponse,
    DestroyResponse, Error, ExecRequest, ExecResponse, ExecResult, FeedbackRequest,
    FeedbackResponse, ForkResponse, ScaleRequest, ScaleResponse, SleepResponse,
    TrialRequest, TrialResponse, WakeResponse,
};

const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// ChronoVM SDK client.
#[derive(Debug, Clone)]
pub struct ChronoVmClient {
    client: Client,
    /// The base URL (for testing).
    pub base_url: String,
    api_key: Option<String>,
}

impl ChronoVmClient {
    fn authed_post(&self, url: &str) -> reqwest::RequestBuilder {
        let req = self.client.post(url);
        match &self.api_key {
            Some(key) if !key.is_empty() => req.bearer_auth(key),
            _ => req,
        }
    }

    fn authed_delete(&self, url: &str) -> reqwest::RequestBuilder {
        let req = self.client.delete(url);
        match &self.api_key {
            Some(key) if !key.is_empty() => req.bearer_auth(key),
            _ => req,
        }
    }
    /// Create a new client with an explicit API key.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use chronovm::ChronoVmClient;
    ///
    /// let client = ChronoVmClient::new("cvm_trk_abc123")?;
    /// # Ok::<(), chronovm::Error>(())
    /// ```
    pub fn new(api_key: &str) -> Result<Self, Error> {
        Self::with_base_url(DEFAULT_BASE_URL, api_key)
    }

    /// Create a client from environment variables.
    ///
    /// Reads:
    /// - `CHRONOVM_API_KEY` (required)
    /// - `CHRONOVM_BASE_URL` (optional, defaults to `https://chronovm.com`)
    ///
    /// # Example
    ///
    /// ```no_run
    /// use chronovm::ChronoVmClient;
    ///
    /// let client = ChronoVmClient::from_env()?;
    /// # Ok::<(), chronovm::Error>(())
    /// ```
    pub fn from_env() -> Result<Self, Error> {
        let api_key = env::var("CHRONOVM_API_KEY")
            .map_err(|_| Error::Env("CHRONOVM_API_KEY".to_string()))?;
        let base_url = env::var("CHRONOVM_BASE_URL")
            .unwrap_or_else(|_| DEFAULT_BASE_URL.to_string());

        Self::with_base_url(&base_url, &api_key)
    }

    /// Create a client with a custom base URL and API key.
    pub fn with_base_url(base_url: &str, api_key: &str) -> Result<Self, Error> {
        let normalized = base_url.trim_end_matches('/').to_string();

        // Validate it looks like a URL.
        if !normalized.starts_with("http://") && !normalized.starts_with("https://") {
            return Err(Error::InvalidUrl(base_url.to_string()));
        }

        let client = Client::builder()
            .user_agent("chronovm-rust/0.1.0")
            .build()?;

        Ok(Self {
            client,
            base_url: normalized,
            api_key: Some(api_key.to_string()),
        })
    }

    /// Mint a trial API key (zero-browser, no signup).
    ///
    /// POST /edge/v1/agent/trial
    ///
    /// # Example
    ///
    /// ```no_run
    /// use chronovm::ChronoVmClient;
    ///
    /// # async fn example() -> Result<(), chronovm::Error> {
    /// let client = ChronoVmClient::new("dummy")?;
    /// let trial = client.mint_trial_key("my-agent", "testing").await?;
    /// println!("Trial key: {}", trial.api_key);
    /// # Ok(())
    /// # }
    /// ```
    pub async fn mint_trial_key(
        &self,
        agent_name: &str,
        purpose: &str,
    ) -> Result<TrialResponse, Error> {
        let req = TrialRequest {
            agent_name: agent_name.to_string(),
            purpose: purpose.to_string(),
        };

        let url = format!("{}/edge/v1/agent/trial", self.base_url);
        let resp = self.client.post(&url).json(&req).send().await?;

        self.handle_response(resp, &url).await
    }

    /// Create a sandbox.
    ///
    /// POST /edge/v1/sandboxes
    pub async fn create_sandbox(
        &self,
        req: &CreateSandboxRequest,
    ) -> Result<CreateSandboxResponse, Error> {
        let url = format!("{}/edge/v1/sandboxes", self.base_url);
        let resp = self.authed_post(&url).json(req).send().await?;

        self.handle_response(resp, &url).await
    }

    /// Execute a command inside a sandbox.
    ///
    /// POST /edge/v1/sandboxes/{vm_id}/exec
    pub async fn exec(
        &self,
        vm_id: &str,
        req: &ExecRequest,
    ) -> Result<ExecResult, Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/exec", self.base_url, vm_id);
        let resp = self.authed_post(&url).json(req).send().await?;

        let exec_resp: ExecResponse = self.handle_response(resp, &url).await?;
        Ok(self.extract_exec_result(&exec_resp))
    }

    /// Create a checkpoint.
    ///
    /// POST /edge/v1/sandboxes/{vm_id}/checkpoint
    pub async fn checkpoint(
        &self,
        vm_id: &str,
        label: Option<&str>,
    ) -> Result<CheckpointResponse, Error> {
        let req = CheckpointRequest {
            label: label.map(String::from),
        };

        let url = format!("{}/edge/v1/sandboxes/{}/checkpoint", self.base_url, vm_id);
        let resp = self.authed_post(&url).json(&req).send().await?;

        let mut parsed: CheckpointResponse = self.handle_response(resp, &url).await?;
        if parsed.checkpoint_id.is_empty()
            && let Some(ref daemon) = parsed.daemon
            && let Some(id) = daemon
                .get("checkpoint_id")
                .or_else(|| daemon.get("ckpt_id"))
                .or_else(|| daemon.get("id"))
                .and_then(|v| v.as_str())
        {
            parsed.checkpoint_id = id.to_string();
        }
        if parsed.merkle_root.is_empty()
            && let Some(ref daemon) = parsed.daemon
            && let Some(root) = daemon
                .get("merkle_root")
                .or_else(|| daemon.get("merkle_disk_root"))
                .and_then(|v| v.as_str())
        {
            parsed.merkle_root = root.to_string();
        }
        Ok(parsed)
    }

    /// Fork a new sandbox from a checkpoint.
    ///
    /// POST /edge/v1/sandboxes (with `template` set to `checkpoint_id`)
    pub async fn fork(
        &self,
        _vm_id: &str,
        checkpoint_id: &str,
    ) -> Result<ForkResponse, Error> {
        let req = serde_json::json!({
            "template": checkpoint_id,
            "from_checkpoint": checkpoint_id,
        });

        let url = format!("{}/edge/v1/sandboxes", self.base_url);
        let resp = self.authed_post(&url).json(&req).send().await?;

        self.handle_response(resp, &url).await
    }

    /// Scale a sandbox.
    ///
    /// POST /edge/v1/sandboxes/{vm_id}/scale
    pub async fn scale(
        &self,
        vm_id: &str,
        vcpus: Option<u32>,
        mem_mib: Option<u32>,
    ) -> Result<ScaleResponse, Error> {
        let req = ScaleRequest { vcpus, mem_mib };

        let url = format!("{}/edge/v1/sandboxes/{}/scale", self.base_url, vm_id);
        let resp = self.authed_post(&url).json(&req).send().await?;

        self.handle_response(resp, &url).await
    }

    /// Sleep (snapshot to $0 idle).
    ///
    /// POST /edge/v1/sandboxes/{vm_id}/sleep
    pub async fn sleep(&self, vm_id: &str) -> Result<SleepResponse, Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/sleep", self.base_url, vm_id);
        let resp = self
            .authed_post(&url)
            .json(&serde_json::json!({}))
            .send()
            .await?;

        self.handle_response(resp, &url).await
    }

    /// Wake from checkpoint.
    ///
    /// POST /edge/v1/sandboxes/{vm_id}/wake
    pub async fn wake(&self, vm_id: &str) -> Result<WakeResponse, Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/wake", self.base_url, vm_id);
        let resp = self
            .authed_post(&url)
            .json(&serde_json::json!({}))
            .send()
            .await?;

        self.handle_response(resp, &url).await
    }

    /// Destroy a sandbox (idempotent on 404).
    ///
    /// DELETE /edge/v1/sandboxes/{vm_id}
    pub async fn destroy(&self, vm_id: &str) -> Result<DestroyResponse, Error> {
        let url = format!("{}/edge/v1/sandboxes/{}", self.base_url, vm_id);
        let resp = self.authed_delete(&url).send().await?;

        // Idempotent: 404 means already destroyed.
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(DestroyResponse {
                ok: true,
                vm_id: vm_id.to_string(),
            });
        }

        self.handle_response(resp, &url).await
    }

    /// Submit feedback.
    ///
    /// POST /edge/v1/feedback
    pub async fn submit_feedback(
        &self,
        req: &FeedbackRequest,
    ) -> Result<FeedbackResponse, Error> {
        let url = format!("{}/edge/v1/feedback", self.base_url);
        let resp = self.authed_post(&url).json(req).send().await?;

        self.handle_response(resp, &url).await
    }

    /// Handle HTTP response and parse JSON.
    async fn handle_response<T>(&self, resp: Response, url: &str) -> Result<T, Error>
    where
        T: serde::de::DeserializeOwned,
    {
        let status = resp.status();
        let body = resp.text().await?;

        if !status.is_success() {
            return Err(Error::api(status, url.to_string(), body));
        }

        if body.is_empty() {
            return Err(Error::MissingField("empty response body".to_string()));
        }

        let parsed: T = serde_json::from_str(&body)?;
        Ok(parsed)
    }

    /// Extract cleaned exec result from daemon or top-level fields.
    pub fn extract_exec_result(&self, resp: &ExecResponse) -> ExecResult {
        let stdout = if let Some(ref daemon) = resp.daemon {
            daemon.clean_stdout.as_ref().cloned().unwrap_or_else(|| daemon.stdout.clone())
        } else {
            resp.stdout.as_deref().unwrap_or("").to_string()
        };

        let stderr = if let Some(ref daemon) = resp.daemon {
            daemon.stderr.clone()
        } else {
            resp.stderr.as_deref().unwrap_or("").to_string()
        };

        let exit_code = if let Some(ref daemon) = resp.daemon {
            daemon.exit_code.unwrap_or(0)
        } else {
            resp.exit_code.unwrap_or(0)
        };

        let elapsed_ms = if let Some(ref daemon) = resp.daemon {
            daemon.elapsed_ms.unwrap_or(0.0)
        } else {
            resp.elapsed_ms.unwrap_or(0.0)
        };

        let merkle_root = resp.daemon.as_ref().and_then(|d| d.merkle_disk_root.clone());

        let ok = resp.ok && (resp.daemon.as_ref().map(|d| d.ok).unwrap_or(true));

        ExecResult {
            ok,
            vm_id: resp.vm_id.clone(),
            stdout,
            stderr,
            exit_code,
            elapsed_ms,
            merkle_root,
        }
    }
}