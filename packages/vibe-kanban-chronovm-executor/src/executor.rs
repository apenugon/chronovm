// ChronoVM-backed implementation of Vibe Kanban's `StandardCodingAgentExecutor`.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use reqwest::{Client, Method};
use tokio::sync::RwLock;

use crate::client::{
    build_wrapped_command, decode_base64_lenient, encode_base64, extract_exit_code,
    shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse,
    ExecRequestPayload, ExecResponse, EXIT_SENTINEL_PREFIX, CMD_DONE_PREFIX,
};
use crate::contract::{
    BaseAgentCapability, ExecutorConfig, ExecutionEnv, SpawnedSession,
    StandardCodingAgentExecutor,
};
use crate::error::ExecutorError;

/// ChronoVM-backed Vibe Kanban executor.
pub struct ChronoVmCodingAgentExecutor {
    cfg: ChronoVmConfig,
    client: Client,
    /// In-memory session registry: session_id -> (sandbox_id, latest_checkpoint_id).
    sessions: Arc<RwLock<BTreeMap<String, (String, String)>>>,
    /// In-memory checkpoint registry: message_id -> checkpoint_id.
    checkpoints: Arc<RwLock<BTreeMap<String, String>>>,
}

impl ChronoVmCodingAgentExecutor {
    /// Build an executor with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ExecutorError::HttpSetup`] if the HTTP client cannot be built.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, ExecutorError> {
        let client = Client::builder()
            .user_agent(concat!(
                "vibe-kanban-chronovm-executor/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ExecutorError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            sessions: Arc::new(RwLock::new(BTreeMap::new())),
            checkpoints: Arc::new(RwLock::new(BTreeMap::new())),
        })
    }

    /// Build an executor from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, ExecutorError> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    fn base(&self) -> String {
        self.cfg.base_url.trim_end_matches('/').to_string()
    }

    fn sandboxes_url(&self) -> String {
        format!("{}/edge/v1/sandboxes", self.base())
    }

    fn sandbox_url(&self, sandbox_id: &str) -> String {
        format!("{}/edge/v1/sandboxes/{sandbox_id}", self.base())
    }

    fn sandbox_subpath(&self, sandbox_id: &str, suffix: &str) -> String {
        format!("{}{}", self.sandbox_url(sandbox_id), suffix)
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        client: &Client,
        method: Method,
        url: &str,
        api_key: &str,
        body: &impl serde::Serialize,
        operation: &'static str,
    ) -> Result<T, ExecutorError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| ExecutorError::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(ExecutorError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>()
            .await
            .map_err(|e| ExecutorError::Decode {
                operation,
                message: e.to_string(),
            })
    }

    async fn send_empty_body(
        client: &Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), ExecutorError> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| ExecutorError::Remote {
                operation,
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ExecutorError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        Ok(())
    }

    /// Create a new sandbox from the configured template or a checkpoint.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn create_sandbox(
        &self,
        req: &CreateSandboxRequest,
    ) -> Result<String, ExecutorError> {
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            req,
            "create sandbox",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(ExecutorError::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Execute a shell command inside a sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    async fn exec_on(
        &self,
        sandbox_id: &str,
        command: &str,
        env: &BTreeMap<String, String>,
    ) -> Result<(String, String, i32), ExecutorError> {
        let url = self.sandbox_subpath(sandbox_id, "/exec");
        let wrapped = build_wrapped_command(command, env);
        let body = ExecRequestPayload { command: &wrapped };
        let resp: ExecResponse = Self::send_json(
            &self.client,
            Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;

        let stdout_raw = resp.raw_stdout();
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);

        // Precedence: __VK_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };

        Ok((clean_stdout, resp.raw_stderr(), exit_code))
    }

    /// Take a checkpoint of a sandbox and return its id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id.
    pub async fn checkpoint(&self, sandbox_id: &str) -> Result<String, ExecutorError> {
        let url = self.sandbox_subpath(sandbox_id, "/checkpoint");
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            Method::POST,
            &url,
            &self.cfg.api_key,
            &serde_json::json!({}),
            "checkpoint",
        )
        .await?;
        fn pick(v: &serde_json::Value) -> Option<String> {
            v.as_str().map(ToOwned::to_owned).filter(|s| !s.is_empty())
        }
        fn first_id(v: &serde_json::Value) -> Option<String> {
            ["ckpt_id", "checkpoint_id", "id"]
                .iter()
                .filter_map(|k| pick(v.get(k).unwrap_or(&serde_json::Value::Null)))
                .next()
        }
        resp.get("daemon")
            .and_then(first_id)
            .or_else(|| first_id(&resp))
            .ok_or_else(|| ExecutorError::Decode {
                operation: "checkpoint",
                message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
            })
    }

    /// Sleep a sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep(&self, sandbox_id: &str) -> Result<(), ExecutorError> {
        let url = self.sandbox_subpath(sandbox_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake a sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake(&self, sandbox_id: &str) -> Result<(), ExecutorError> {
        let url = self.sandbox_subpath(sandbox_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Destroy a sandbox by id. `404` is idempotent OK.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy(&self, sandbox_id: &str) -> Result<(), ExecutorError> {
        let url = self.sandbox_url(sandbox_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| ExecutorError::Remote {
                operation: "destroy",
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(ExecutorError::Remote {
                operation: "destroy",
                message: format!("HTTP {status}: {text}"),
            })
        }
    }

    /// Write bytes to a file inside a sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn write_file(
        &self,
        sandbox_id: &str,
        path: &str,
        content: &[u8],
    ) -> Result<(), ExecutorError> {
        let encoded = encode_base64(content);
        let qpath = shell_quote(path);
        let script = format!(
            "mkdir -p \"$(dirname {qpath})\" && printf '%s' {} | base64 -d > {qpath}",
            shell_quote(&encoded),
        );
        let (_, _, exit_code) = self.exec_on(sandbox_id, &script, &BTreeMap::new()).await?;
        if exit_code != 0 {
            return Err(ExecutorError::Remote {
                operation: "write_file",
                message: format!("write exit {exit_code}"),
            });
        }
        Ok(())
    }

    /// Read a file from a sandbox as raw bytes.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn read_file(
        &self,
        sandbox_id: &str,
        path: &str,
    ) -> Result<Vec<u8>, ExecutorError> {
        let script = format!("base64 {}", shell_quote(path));
        let (stdout, _, exit_code) = self.exec_on(sandbox_id, &script, &BTreeMap::new()).await?;
        if exit_code != 0 {
            return Err(ExecutorError::Remote {
                operation: "read_file",
                message: format!("read exit {exit_code}"),
            });
        }
        decode_base64_lenient(&stdout).ok_or(ExecutorError::Decode {
            operation: "read_file",
            message: "guest payload is not valid base64".to_string(),
        })
    }

    /// Read a file as UTF-8.
    ///
    /// # Errors
    ///
    /// Propagates [`read_file`](Self::read_file) errors.
    pub async fn read_file_str(
        &self,
        sandbox_id: &str,
        path: &str,
    ) -> Result<String, ExecutorError> {
        let bytes = self.read_file(sandbox_id, path).await?;
        String::from_utf8(bytes).map_err(|e| ExecutorError::Decode {
            operation: "read_file",
            message: format!("utf-8: {e}"),
        })
    }

    /// Write a UTF-8 string to a file.
    ///
    /// # Errors
    ///
    /// Propagates [`write_file`](Self::write_file) errors.
    pub async fn write_file_str(
        &self,
        sandbox_id: &str,
        path: &str,
        content: &str,
    ) -> Result<(), ExecutorError> {
        self.write_file(sandbox_id, path, content.as_bytes()).await
    }

    /// Sleep a session (if it exists).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep_session(&self, session_id: &str) -> Result<(), ExecutorError> {
        let sessions = self.sessions.read().await;
        let (sandbox_id, _) = sessions
            .get(session_id)
            .ok_or_else(|| ExecutorError::SessionNotFound(session_id.to_string()))?;
        self.sleep(sandbox_id).await
    }

    /// Wake a session (if it exists).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake_session(&self, session_id: &str) -> Result<(), ExecutorError> {
        let sessions = self.sessions.read().await;
        let (sandbox_id, _) = sessions
            .get(session_id)
            .ok_or_else(|| ExecutorError::SessionNotFound(session_id.to_string()))?;
        self.wake(sandbox_id).await
    }

    /// Destroy a session.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn destroy_session(&self, session_id: &str) -> Result<(), ExecutorError> {
        let mut sessions = self.sessions.write().await;
        let (sandbox_id, _) = sessions
            .remove(session_id)
            .ok_or_else(|| ExecutorError::SessionNotFound(session_id.to_string()))?;
        drop(sessions);
        self.destroy(&sandbox_id).await
    }

    /// Destroy all sessions.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn destroy_all_sessions(&self) -> Result<(), ExecutorError> {
        let mut sessions = self.sessions.write().await;
        let ids: Vec<String> = sessions.keys().cloned().collect();
        sessions.clear();
        drop(sessions);
        for id in ids {
            self.destroy_session(&id).await?;
        }
        Ok(())
    }

    /// Get the session's current sandbox id and checkpoint id.
    async fn get_session(&self, session_id: &str) -> Result<(String, String), ExecutorError> {
        let sessions = self.sessions.read().await;
        sessions
            .get(session_id)
            .cloned()
            .ok_or_else(|| ExecutorError::SessionNotFound(session_id.to_string()))
    }

    /// Register a new session.
    pub async fn register_session(&self, session_id: &str, sandbox_id: &str, checkpoint_id: &str) {
        let mut sessions = self.sessions.write().await;
        sessions.insert(session_id.to_string(), (sandbox_id.to_string(), checkpoint_id.to_string()));
    }

    /// Get a checkpoint by message id.
    pub async fn get_checkpoint(&self, message_id: &str) -> Option<String> {
        let checkpoints = self.checkpoints.read().await;
        checkpoints.get(message_id).cloned()
    }

    /// Register a checkpoint for a message.
    pub async fn register_checkpoint(&self, message_id: &str, checkpoint_id: &str) {
        let mut checkpoints = self.checkpoints.write().await;
        checkpoints.insert(message_id.to_string(), checkpoint_id.to_string());
    }
}

#[async_trait::async_trait]
impl StandardCodingAgentExecutor for ChronoVmCodingAgentExecutor {
    fn capabilities(&self) -> Vec<BaseAgentCapability> {
        vec![BaseAgentCapability::SessionFork]
    }

    fn apply_overrides(&mut self, config: &ExecutorConfig) {
        self.cfg.vcpus = config.vcpus;
        self.cfg.mem_mib = config.mem_mib;
        self.cfg.template = config.template.clone();
    }

    async fn spawn(
        &self,
        _current_dir: &Path,
        prompt: &str,
        env: &ExecutionEnv,
    ) -> Result<SpawnedSession, ExecutorError> {
        let session_id = uuid::format_uuid();

        // Create sandbox.
        let req = CreateSandboxRequest {
            template: self.cfg.template.clone(),
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let sandbox_id = self.create_sandbox(&req).await?;

        // Run the agent command.
        let mut full_env = env.vars.clone();
        full_env.insert("CHRONOVM_PROMPT".to_string(), prompt.to_string());
        let command_line = format!(
            "{} $CHRONOVM_PROMPT",
            self.cfg.agent_command
        );
        let (stdout, stderr, exit_code) = self.exec_on(&sandbox_id, &command_line, &full_env).await?;

        // Checkpoint.
        let checkpoint_id = self.checkpoint(&sandbox_id).await?;

        // Register session + checkpoint.
        self.register_session(&session_id, &sandbox_id, &checkpoint_id).await;
        self.register_checkpoint(&session_id, &checkpoint_id).await;

        Ok(SpawnedSession {
            session_id,
            sandbox_id,
            checkpoint_id,
            stdout,
            stderr,
            exit_code,
        })
    }

    async fn spawn_follow_up(
        &self,
        _current_dir: &Path,
        prompt: &str,
        session_id: &str,
        reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedSession, ExecutorError> {
        let (sandbox_id, _checkpoint_id) = self.get_session(session_id).await?;

        let (sandbox_id, _checkpoint_id) = if let Some(msg_id) = reset_to_message_id {
            // Fork from the specified message's checkpoint.
            let ckpt_id = self
                .get_checkpoint(msg_id)
                .await
                .or_else(|| Some(_checkpoint_id.clone()))
                .ok_or_else(|| ExecutorError::SessionNotFound(format!("checkpoint for {msg_id}")))?;

            let req = CreateSandboxRequest {
                template: ckpt_id,
                vcpus: self.cfg.vcpus,
                mem_mib: self.cfg.mem_mib,
            };
            let new_sandbox = self.create_sandbox(&req).await?;

            // Run the follow-up.
            let mut full_env = env.vars.clone();
            full_env.insert("CHRONOVM_PROMPT".to_string(), prompt.to_string());
            let command_line = format!("{} $CHRONOVM_PROMPT", self.cfg.agent_command);
            let (stdout, stderr, exit_code) =
                self.exec_on(&new_sandbox, &command_line, &full_env).await?;

            // Checkpoint the new sandbox.
            let new_checkpoint = self.checkpoint(&new_sandbox).await?;

            // Register the new session.
            let new_session_id = uuid::format_uuid();
            self.register_session(&new_session_id, &new_sandbox, &new_checkpoint).await;
            self.register_checkpoint(&new_session_id, &new_checkpoint).await;

            return Ok(SpawnedSession {
                session_id: new_session_id,
                sandbox_id: new_sandbox,
                checkpoint_id: new_checkpoint,
                stdout,
                stderr,
                exit_code,
            });
        } else {
            // Reuse the existing sandbox.
            (sandbox_id, _checkpoint_id)
        };

        // Run the follow-up in the existing sandbox.
        let mut full_env = env.vars.clone();
        full_env.insert("CHRONOVM_PROMPT".to_string(), prompt.to_string());
        let command_line = format!("{} $CHRONOVM_PROMPT", self.cfg.agent_command);
        let (stdout, stderr, exit_code) = self.exec_on(&sandbox_id, &command_line, &full_env).await?;

        // Checkpoint.
        let checkpoint_id = self.checkpoint(&sandbox_id).await?;

        // Update the session.
        self.register_session(session_id, &sandbox_id, &checkpoint_id).await;
        self.register_checkpoint(session_id, &checkpoint_id).await;

        Ok(SpawnedSession {
            session_id: session_id.to_string(),
            sandbox_id,
            checkpoint_id,
            stdout,
            stderr,
            exit_code,
        })
    }
}

/// UUID formatting helper (zero-unsafe).
mod uuid {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);

    /// Generate a simple session id.
    #[must_use]
    pub fn format_uuid() -> String {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        format!("vk-session-{n}")
    }
}