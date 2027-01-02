//! [`ChronoVmXerjIndexer`] and [`XerjSandboxIndexer`]: the indexing seam that
//! executes XERJ's untrusted-repository cloning, BM25/kNN/hybrid
//! auto-indexing, `/__memory` agentic memory, and reference-coding
//! verification inside hardware-isolated ChronoVM Linux 6.12 KVM microVMs.
//!
//! The indexer models XERJ's corpus lifecycle:
//!
//! - `prepare_corpus` provisions an isolated microVM per corpus identity,
//! - `ingest_document` / `read_document` move documents in and out
//!   (base64 round-trips through the guest),
//! - `run_index_command` executes an arbitrary index-build command with
//!   optional `cwd` / timeout inside the corpus microVM,
//! - `write_memory` / `read_memory` persist XERJ's `/__memory` agentic memory
//!   entries as plain files under `/workspace/__memory/<namespace>/<key>`
//!   (safe keys — no `..` path traversal, no `/`, no NUL),
//! - `snapshot_index` captures a Merkle CoW index snapshot for provenance
//!   and cheap query-worker forks,
//! - `fork_query_worker` replays an index snapshot into a fresh registered
//!   query microVM (both created AND forked names are registered in
//!   [`ChronoVmEngine`] so cleanup never leaks a VM),
//! - `sleep_corpus` / `wake_corpus` park idle corpora at `$0/hr`,
//! - `destroy_corpus` tears the corpus down idempotently (404 = success).

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use tracing::{debug, info};

use crate::client::{ChronoVmConfig, ExecOutcome, MEMORY_RELATIVE_DIR};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// XERJ retrieval/index mode executed inside the corpus microVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexMode {
    /// Classic BM25 lexical ranking.
    Bm25,
    /// k-nearest-neighbor dense vector retrieval.
    Knn,
    /// BM25 + kNN hybrid fusion.
    Hybrid,
}

impl IndexMode {
    /// Stable snake_case wire name for this mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bm25 => "bm25",
            Self::Knn => "knn",
            Self::Hybrid => "hybrid",
        }
    }

    /// Whether this mode needs a dense embedding index (kNN or hybrid).
    #[must_use]
    pub const fn requires_vectors(self) -> bool {
        matches!(self, Self::Knn | Self::Hybrid)
    }
}

/// Specification of a XERJ corpus to index inside an isolated KVM microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CorpusSpec {
    /// Logical corpus name (also the sandbox registration key).
    pub name: String,
    /// Absolute workspace directory inside the microVM.
    pub workspace_dir: String,
    /// Retrieval/index mode for the corpus.
    pub mode: IndexMode,
    /// vCPU count for the corpus microVM.
    pub vcpus: u32,
    /// Memory (MiB) for the corpus microVM.
    pub mem_mib: u32,
}

impl CorpusSpec {
    /// Build a spec with sensible defaults for a given corpus name.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            workspace_dir: crate::client::DEFAULT_WORKSPACE_DIR.to_string(),
            mode: IndexMode::Hybrid,
            vcpus: crate::client::DEFAULT_VCPUS,
            mem_mib: crate::client::DEFAULT_MEM_MIB,
        }
    }

    /// Builder: override the index mode.
    #[must_use]
    pub fn with_mode(mut self, mode: IndexMode) -> Self {
        self.mode = mode;
        self
    }

    /// Builder: override the workspace dir.
    #[must_use]
    pub fn with_workspace_dir(mut self, dir: impl Into<String>) -> Self {
        self.workspace_dir = dir.into();
        self
    }

    /// Validate spec fields.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`] describing the first violation.
    pub fn validate(&self) -> Result<(), Error> {
        if self.name.trim().is_empty() {
            return Err(Error::Invalid("corpus name must not be empty".to_string()));
        }
        if !self.workspace_dir.starts_with('/') {
            return Err(Error::Invalid("workspace_dir must be absolute".to_string()));
        }
        if self.vcpus == 0 {
            return Err(Error::Invalid("vcpus must be > 0".to_string()));
        }
        if self.mem_mib == 0 {
            return Err(Error::Invalid("mem_mib must be > 0".to_string()));
        }
        Ok(())
    }

    /// Absolute on-disk path (inside the microVM) of the corpus's
    /// `/__memory` root directory.
    #[must_use]
    pub fn memory_root(&self) -> String {
        format!("{}/{MEMORY_RELATIVE_DIR}", self.workspace_dir.trim_end_matches('/'))
    }
}

/// Receipt for a Merkle CoW XERJ index snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IndexSnapshot {
    /// Corpus the snapshot was taken from.
    pub corpus_name: String,
    /// Sandbox id the snapshot was taken from.
    pub sandbox_id: String,
    /// Merkle CoW checkpoint id.
    pub ckpt_id: String,
    /// Index mode of the snapshotted corpus.
    pub mode: IndexMode,
}

/// One XERJ `/__memory` agentic memory entry, persisted as a plain file under
/// `/workspace/__memory/<namespace>/<key>` inside the KVM microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MemoryEntry {
    /// Memory namespace (e.g. an agent or repo id).
    pub namespace: String,
    /// Memory key within the namespace.
    pub key: String,
    /// Serialized memory value.
    pub value: String,
}

impl MemoryEntry {
    /// Build an entry.
    #[must_use]
    pub fn new(
        namespace: impl Into<String>,
        key: impl Into<String>,
        value: impl Into<String>,
    ) -> Self {
        Self {
            namespace: namespace.into(),
            key: key.into(),
            value: value.into(),
        }
    }

    /// Validate that `namespace` and `key` are safe single path segments:
    /// non-empty, no NUL bytes, and no path separators or `..` traversal
    /// that could escape `/workspace/__memory/<namespace>/`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`] describing the first violation.
    pub fn validate(&self) -> Result<(), Error> {
        validate_segment("namespace", &self.namespace)?;
        validate_segment("key", &self.key)
    }

    /// Absolute on-disk path (inside the microVM) of this entry, given the
    /// corpus's workspace dir.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`] when `namespace`/`key` would escape the
    /// memory root.
    pub fn path(&self, workspace_dir: &str) -> Result<String, Error> {
        self.validate()?;
        Ok(format!(
            "{}/{MEMORY_RELATIVE_DIR}/{}/{}",
            workspace_dir.trim_end_matches('/'),
            self.namespace,
            self.key
        ))
    }
}

/// Validate that `what` is a safe single path segment.
fn validate_segment(what: &str, seg: &str) -> Result<(), Error> {
    if seg.trim().is_empty() {
        return Err(Error::Invalid(format!("{what} must not be empty")));
    }
    if seg.contains('\0') {
        return Err(Error::Invalid(format!("{what} must not contain NUL")));
    }
    if seg.contains('/') {
        return Err(Error::Invalid(format!(
            "{what} must not contain '/' (single path segment only)"
        )));
    }
    if seg.contains("..") {
        return Err(Error::Invalid(format!(
            "{what} must not contain '..' (no path traversal)"
        )));
    }
    if seg == "." {
        return Err(Error::Invalid(format!("{what} must not be '.'")));
    }
    Ok(())
}

/// Async trait for XERJ sandbox indexers backed by hardware-isolated ChronoVM
/// microVMs.
#[async_trait]
pub trait XerjSandboxIndexer: Send + Sync {
    /// Provision an isolated corpus microVM from `spec` and register it under
    /// `spec.name`. Returns the sandbox id.
    ///
    /// # Errors
    ///
    /// Propagates validation / provisioning / HTTP errors.
    async fn prepare_corpus(&self, spec: &CorpusSpec) -> Result<String, Error>;

    /// Write `content` to `path` inside the `corpus_name` microVM.
    ///
    /// # Errors
    ///
    /// Propagates validation / HTTP / process errors.
    async fn ingest_document(
        &self,
        corpus_name: &str,
        path: &str,
        content: &[u8],
    ) -> Result<(), Error>;

    /// Read `path` from the `corpus_name` microVM as bytes.
    ///
    /// # Errors
    ///
    /// Propagates HTTP / decode errors.
    async fn read_document(&self, corpus_name: &str, path: &str) -> Result<Vec<u8>, Error>;

    /// Run an index-build / verification command inside the `corpus_name`
    /// microVM, optionally inside `cwd` under a wall-clock timeout.
    ///
    /// # Errors
    ///
    /// Propagates HTTP and timeout errors (a non-zero exit is reported on the
    /// outcome, not as an `Err`).
    async fn run_index_command(
        &self,
        corpus_name: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<ExecOutcome, Error>;

    /// Persist a `/__memory` agentic memory entry as a file under
    /// `<workspace_dir>/__memory/<namespace>/<key>` inside the microVM.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`] when `namespace`/`key` would escape the
    /// memory root; otherwise propagates write errors.
    async fn write_memory(&self, corpus_name: &str, entry: &MemoryEntry) -> Result<(), Error>;

    /// Read back a `/__memory` entry previously written with
    /// [`XerjSandboxIndexer::write_memory`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`] on unsafe keys; otherwise propagates read
    /// / decode errors.
    async fn read_memory(&self, corpus_name: &str, entry: &MemoryEntry) -> Result<String, Error>;

    /// Capture a Merkle CoW [`IndexSnapshot`] of the corpus for provenance and
    /// cheap query-worker forks.
    ///
    /// # Errors
    ///
    /// Propagates HTTP / decode errors.
    async fn snapshot_index(&self, corpus_name: &str) -> Result<IndexSnapshot, Error>;

    /// Fork a fresh query-worker microVM named `worker_name` from an index
    /// snapshot's checkpoint. The forked name is registered so cleanup never
    /// leaks it.
    ///
    /// # Errors
    ///
    /// Propagates validation / HTTP / decode errors.
    async fn fork_query_worker(
        &self,
        snapshot: &IndexSnapshot,
        worker_name: &str,
    ) -> Result<String, Error>;

    /// Park the `corpus_name` corpus microVM at `$0/hr` (idle sleep between
    /// indexing sessions).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn sleep_corpus(&self, corpus_name: &str) -> Result<(), Error>;

    /// Wake the hibernated `corpus_name` corpus microVM.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn wake_corpus(&self, corpus_name: &str) -> Result<(), Error>;

    /// Destroy the `corpus_name` corpus microVM idempotently (unknown corpora
    /// and already-destroyed sandboxes succeed via 404-tolerant destroy).
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    async fn destroy_corpus(&self, corpus_name: &str) -> Result<(), Error>;
}

/// Lifecycle state of a corpus microVM, tracked per registered corpus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorpusState {
    /// Awake and indexed.
    Ready,
    /// Hibernated at `$0/hr`.
    Asleep,
}

#[derive(Debug, Clone)]
struct CorpusRecord {
    state: CorpusState,
    sandbox_id: String,
    mode: IndexMode,
    workspace_dir: String,
    last_ckpt_id: Option<String>,
}

/// Test-only mirror of the private corpus record.
#[derive(Debug, Clone)]
pub struct CorpusRecordForTest {
    /// Lifecycle state.
    pub state: CorpusState,
    /// Underlying sandbox id.
    pub sandbox_id: String,
    /// Index mode.
    pub mode: IndexMode,
    /// Absolute workspace dir.
    pub workspace_dir: String,
    /// Latest checkpoint id.
    pub last_ckpt_id: Option<String>,
}

impl From<CorpusRecordForTest> for CorpusRecord {
    fn from(v: CorpusRecordForTest) -> Self {
        Self {
            state: v.state,
            sandbox_id: v.sandbox_id,
            mode: v.mode,
            workspace_dir: v.workspace_dir,
            last_ckpt_id: v.last_ckpt_id,
        }
    }
}

/// Concrete [`XerjSandboxIndexer`] implementation backed by ChronoVM Edge.
#[derive(Debug)]
pub struct ChronoVmXerjIndexer {
    engine: Arc<ChronoVmEngine>,
    corpora: Arc<RwLock<HashMap<String, CorpusRecord>>>,
}

impl ChronoVmXerjIndexer {
    /// Build an indexer from an engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            engine: Arc::new(engine),
            corpora: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Build an indexer wrapped in an [`Arc`] for shared use.
    #[must_use]
    pub fn arc(engine: ChronoVmEngine) -> Arc<Self> {
        Arc::new(Self::new(engine))
    }

    /// Build an indexer from an API key with the default base URL.
    ///
    /// # Errors
    ///
    /// Propagates engine construction errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self::new(ChronoVmEngine::from_api_key(api_key)?))
    }

    /// Accessor for the underlying engine.
    #[must_use]
    pub fn engine(&self) -> &ChronoVmEngine {
        &self.engine
    }

    async fn ensure_registered(&self, corpus_name: &str) -> Result<CorpusRecord, Error> {
        let corpora = self.corpora.read().await;
        corpora.get(corpus_name).cloned().ok_or_else(|| {
            Error::Unavailable(format!("corpus {corpus_name} is not registered"))
        })
    }

    async fn put_record(&self, corpus_name: &str, record: CorpusRecord) {
        self.corpora.write().await.insert(corpus_name.to_string(), record);
    }

    /// Test helper: install a local corpus record without network calls.
    pub async fn put_corpus_record_for_test(&self, corpus_name: &str, record: CorpusRecordForTest) {
        self.put_record(corpus_name, record.into()).await;
    }

    /// Build an indexer from `CHRONOVM_API_KEY`, falling back to a placeholder
    /// key when unset (so live tests compile and only fail at request time).
    #[must_use]
    pub fn from_env_or_demo() -> Self {
        let api_key = ChronoVmConfig::from_lookup(crate::client::API_KEY_ENV)
            .unwrap_or_else(|| "missing-key".to_string());
        Self::from_api_key(api_key).expect("indexer")
    }
}

#[async_trait]
impl XerjSandboxIndexer for ChronoVmXerjIndexer {
    async fn prepare_corpus(&self, spec: &CorpusSpec) -> Result<String, Error> {
        spec.validate()?;
        let template = self.engine.config().template.clone();
        let sandbox_id = self
            .engine
            .create_registered_sandbox(&spec.name, &template, spec.vcpus, spec.mem_mib)
            .await?;
        // Provision both workspace_dir and /__memory root inside the microVM.
        let prep_cmd = format!(
            "mkdir -p {} {}",
            crate::client::shell_quote(&spec.workspace_dir),
            crate::client::shell_quote(&spec.memory_root())
        );
        self.engine.exec_in(&sandbox_id, &prep_cmd, None, None).await?;
        let record = CorpusRecord {
            state: CorpusState::Ready,
            sandbox_id: sandbox_id.clone(),
            mode: spec.mode,
            workspace_dir: spec.workspace_dir.clone(),
            last_ckpt_id: None,
        };
        self.put_record(&spec.name, record).await;
        info!(
            "xerj corpus {} ready on sandbox {sandbox_id} (mode {:?})",
            spec.name, spec.mode
        );
        Ok(sandbox_id)
    }

    async fn ingest_document(
        &self,
        corpus_name: &str,
        path: &str,
        content: &[u8],
    ) -> Result<(), Error> {
        let record = self.ensure_registered(corpus_name).await?;
        debug!(
            "xerj corpus {corpus_name}: ingesting {} bytes to {path}",
            content.len()
        );
        self.engine
            .write_file_bytes(&record.sandbox_id, path, content, None)
            .await
    }

    async fn read_document(&self, corpus_name: &str, path: &str) -> Result<Vec<u8>, Error> {
        let record = self.ensure_registered(corpus_name).await?;
        debug!("xerj corpus {corpus_name}: reading document {path}");
        self.engine.read_file_bytes(&record.sandbox_id, path, None).await
    }

    async fn run_index_command(
        &self,
        corpus_name: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<ExecOutcome, Error> {
        let record = self.ensure_registered(corpus_name).await?;
        info!("xerj corpus {corpus_name}: running index command");
        self.engine
            .exec_in(&record.sandbox_id, command, cwd, timeout_secs)
            .await
    }

    async fn write_memory(&self, corpus_name: &str, entry: &MemoryEntry) -> Result<(), Error> {
        let record = self.ensure_registered(corpus_name).await?;
        let path = entry.path(&record.workspace_dir)?;
        debug!("xerj corpus {corpus_name}: writing /__memory {path}");
        self.engine
            .write_file_bytes(&record.sandbox_id, &path, entry.value.as_bytes(), None)
            .await
    }

    async fn read_memory(&self, corpus_name: &str, entry: &MemoryEntry) -> Result<String, Error> {
        let record = self.ensure_registered(corpus_name).await?;
        let path = entry.path(&record.workspace_dir)?;
        debug!("xerj corpus {corpus_name}: reading /__memory {path}");
        let bytes = self.engine.read_file_bytes(&record.sandbox_id, &path, None).await?;
        String::from_utf8(bytes).map_err(|e| Error::Decode {
            operation: "read memory",
            message: e.to_string(),
        })
    }

    async fn snapshot_index(&self, corpus_name: &str) -> Result<IndexSnapshot, Error> {
        let record = self.ensure_registered(corpus_name).await?;
        let ckpt_id = self.engine.checkpoint_sandbox(&record.sandbox_id).await?;
        let updated = CorpusRecord {
            state: record.state,
            sandbox_id: record.sandbox_id.clone(),
            mode: record.mode,
            workspace_dir: record.workspace_dir.clone(),
            last_ckpt_id: Some(ckpt_id.clone()),
        };
        self.put_record(corpus_name, updated).await;
        Ok(IndexSnapshot {
            corpus_name: corpus_name.to_string(),
            sandbox_id: record.sandbox_id,
            ckpt_id,
            mode: record.mode,
        })
    }

    async fn fork_query_worker(
        &self,
        snapshot: &IndexSnapshot,
        worker_name: &str,
    ) -> Result<String, Error> {
        if worker_name.trim().is_empty() {
            return Err(Error::Invalid("worker name must not be empty".to_string()));
        }
        if snapshot.ckpt_id.trim().is_empty() {
            return Err(Error::Invalid("snapshot ckpt_id must not be empty".to_string()));
        }
        let workspace_dir = {
            let corpora = self.corpora.read().await;
            corpora
                .get(&snapshot.corpus_name)
                .map(|r| r.workspace_dir.clone())
                .unwrap_or_else(|| crate::client::DEFAULT_WORKSPACE_DIR.to_string())
        };
        let cfg = self.engine.config();
        // Register the forked query worker (both created AND forked names must
        // be tracked so destroy_all_sandboxes tears everything down).
        let sandbox_id = self
            .engine
            .fork_registered_sandbox(
                &snapshot.ckpt_id,
                worker_name,
                cfg.vcpus,
                cfg.mem_mib,
            )
            .await?;
        let record = CorpusRecord {
            state: CorpusState::Ready,
            sandbox_id: sandbox_id.clone(),
            mode: snapshot.mode,
            workspace_dir,
            last_ckpt_id: Some(snapshot.ckpt_id.clone()),
        };
        self.put_record(worker_name, record).await;
        info!("xerj query worker forked as {worker_name} (sandbox {sandbox_id})");
        Ok(sandbox_id)
    }

    async fn sleep_corpus(&self, corpus_name: &str) -> Result<(), Error> {
        let record = self.ensure_registered(corpus_name).await?;
        debug!("xerj corpus {corpus_name}: sleeping at $0/hr");
        self.engine.sleep_sandbox(&record.sandbox_id).await?;
        let updated = CorpusRecord {
            state: CorpusState::Asleep,
            sandbox_id: record.sandbox_id,
            mode: record.mode,
            workspace_dir: record.workspace_dir,
            last_ckpt_id: record.last_ckpt_id,
        };
        self.put_record(corpus_name, updated).await;
        Ok(())
    }

    async fn wake_corpus(&self, corpus_name: &str) -> Result<(), Error> {
        let record = self.ensure_registered(corpus_name).await?;
        debug!("xerj corpus {corpus_name}: waking");
        self.engine.wake_sandbox(&record.sandbox_id).await?;
        let updated = CorpusRecord {
            state: CorpusState::Ready,
            sandbox_id: record.sandbox_id,
            mode: record.mode,
            workspace_dir: record.workspace_dir,
            last_ckpt_id: record.last_ckpt_id,
        };
        self.put_record(corpus_name, updated).await;
        Ok(())
    }

    async fn destroy_corpus(&self, corpus_name: &str) -> Result<(), Error> {
        // Idempotent: destroy_registered_sandbox treats 404 as success, and an
        // unregistered name is a no-op.
        self.engine.destroy_registered_sandbox(corpus_name).await?;
        let mut corpora = self.corpora.write().await;
        corpora.remove(corpus_name);
        debug!("xerj corpus {corpus_name} destroyed");
        Ok(())
    }
}
