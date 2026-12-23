use crate::config::Config;
use crate::control::{write_atomic, Control};
use crate::docs;
use crate::engine::{self, DownloadOptions, SelectionOptions, VerifyItem, VerifyOptions};
use crate::hf::{FileProgress, ProgressFn};
use crate::import::{self, ImportMode, ImportOptions};
use crate::index::{build, human_bytes, write_cache, ArchiveIndex};
use crate::scan;
use crate::sharing::manager::{
    BackfillSummary, MetadataDownloadReport, ShareStart, SharingManager, SharingStatus,
};
use crate::sharing::state::ItemMode;
use anyhow::{anyhow, Context, Result};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, RwLock};
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub unit: String,
    /// Overall bytes for phases that know them (local import).
    #[serde(default)]
    pub bytes_done: u64,
    #[serde(default)]
    pub bytes_total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub status: JobStatus,
    pub created_at: String,
    pub started_at: String,
    pub finished_at: String,
    pub item_ids: Vec<String>,
    pub params: Value,
    pub log_path: String,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub stage: String,
    pub message: String,
    pub progress: Option<Progress>,
    pub result: Option<Value>,
}

pub struct JobManager {
    state_dir: PathBuf,
    config: Arc<Config>,
    config_path: PathBuf,
    control: Arc<RwLock<Control>>,
    index: Arc<RwLock<Arc<ArchiveIndex>>>,
    jobs: Mutex<Vec<Job>>,
    /// Cancellation tokens for native engine jobs, which run
    /// inside the Arca process instead of a separate process.
    cancellations: Mutex<HashMap<String, Arc<AtomicBool>>>,
    sharing: Arc<SharingManager>,
    notify: Notify,
}

static JOB_COUNTER: AtomicU64 = AtomicU64::new(1);

enum Outcome {
    Done(Value),
    Failed(String),
    Paused,
    Cancelled,
}

impl JobManager {
    pub fn new(
        config: Arc<Config>,
        config_path: PathBuf,
        control: Arc<RwLock<Control>>,
        index: Arc<RwLock<Arc<ArchiveIndex>>>,
    ) -> Arc<Self> {
        let state_dir = config.state_dir().to_path_buf();
        let mut jobs = load_jobs(&state_dir);
        let now = now_rfc();
        for job in &mut jobs {
            if job.status == JobStatus::Running {
                job.status = JobStatus::Paused;
                job.pid = None;
                job.stage = "interrupted".to_string();
                job.message = "Arca restarted during the job: resume from the UI".to_string();
                job.finished_at = now.clone();
            }
        }
        let sharing = SharingManager::new_or_disabled(config.clone());
        let manager = Arc::new(Self {
            state_dir,
            config,
            config_path,
            control,
            index,
            jobs: Mutex::new(jobs),
            cancellations: Mutex::new(HashMap::new()),
            sharing,
            notify: Notify::new(),
        });
        manager.persist();
        manager
    }

    pub fn start(self: &Arc<Self>) {
        let manager = self.clone();
        tokio::spawn(async move {
            manager.notify.notify_one();
            loop {
                manager.notify.notified().await;
                while let Some(job) = manager.claim_next() {
                    manager.run(job).await;
                }
            }
        });
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Job>> {
        self.jobs
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Stops native jobs and sharing sessions before the process exits.
    /// Returns the ids of sharing sessions that missed the timeout.
    pub async fn shutdown(&self, timeout: Duration) -> Vec<String> {
        {
            let cancellations = self
                .cancellations
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            for token in cancellations.values() {
                token.store(true, Ordering::SeqCst);
            }
        }
        self.notify.notify_waiters();
        match self.sharing.stop_and_wait(None, timeout).await {
            Ok(report) => {
                if !report.timed_out.is_empty() {
                    warn!(
                        sessions = %report.timed_out.join(", "),
                        "sharing shutdown timed out"
                    );
                }
                report.timed_out
            }
            Err(error) => {
                warn!("cannot stop sharing sessions: {error:#}");
                Vec::new()
            }
        }
    }

    fn persist(&self) {
        let jobs = self.lock();
        self.persist_locked(&jobs);
    }

    fn persist_locked(&self, jobs: &[Job]) {
        let data = match serde_json::to_vec_pretty(jobs) {
            Ok(data) => data,
            Err(err) => {
                warn!("failed to serialize jobs: {err}");
                return;
            }
        };
        if let Err(err) = write_atomic(&self.state_dir.join("jobs.json"), &data) {
            warn!("failed to save jobs.json: {err:#}");
        }
    }

    fn update<F>(&self, id: &str, change: F)
    where
        F: FnOnce(&mut Job),
    {
        let mut jobs = self.lock();
        if let Some(job) = jobs.iter_mut().find(|job| job.id == id) {
            change(job);
        }
        self.persist_locked(&jobs);
    }

    pub fn list(&self) -> Vec<Job> {
        let mut jobs = self.lock().clone();
        jobs.sort_by(|a, b| b.id.cmp(&a.id));
        jobs
    }

    pub fn get(&self, id: &str) -> Option<Job> {
        self.lock().iter().find(|job| job.id == id).cloned()
    }

    /// Documentation variants already queued or running. The running job
    /// excludes itself before skipping variants, so two overlapping requests
    /// never generate the same item and language twice.
    pub fn active_docs_variants(&self, exclude: Option<&str>) -> HashSet<(String, String)> {
        docs_variants_in(&self.lock(), exclude)
    }

    pub fn summary(&self) -> Value {
        let jobs = self.lock();
        let running: Vec<Value> = jobs
            .iter()
            .filter(|job| job.status == JobStatus::Running)
            .map(|job| {
                json!({
                    "id": job.id,
                    "kind": job.kind,
                    "title": job.title,
                    "stage": job.stage,
                    "progress": job.progress,
                })
            })
            .collect();
        let queued = jobs
            .iter()
            .filter(|job| job.status == JobStatus::Queued)
            .count();
        let paused = jobs
            .iter()
            .filter(|job| job.status == JobStatus::Paused)
            .count();
        json!({
            "running": running,
            "queued": queued,
            "paused": paused,
            "total": jobs.len(),
        })
    }

    pub fn sharing_status(&self) -> SharingStatus {
        self.sharing.status()
    }

    /// Path of the configuration file this process was started with.
    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub async fn sharing_download_metadata(
        &self,
        input: &str,
        id: &str,
        target: &str,
    ) -> Result<MetadataDownloadReport> {
        self.sharing.download_metadata(input, id, target).await
    }

    pub async fn sharing_set_master(
        &self,
        enabled: bool,
    ) -> Result<crate::sharing::manager::StopReport> {
        self.sharing
            .set_master(enabled, Duration::from_secs(5))
            .await
    }

    pub async fn sharing_start(&self, requested: Option<Vec<String>>) -> Result<Vec<ShareStart>> {
        let ids = match requested.clone() {
            Some(ids) if !ids.is_empty() => ids,
            _ => self
                .sharing
                .state_snapshot()
                .enabled_items()
                .into_iter()
                .map(|item| item.id)
                .collect(),
        };
        if let Some(conflict) = self.active_job_conflict(&ids) {
            return Err(anyhow!(conflict));
        }
        self.sharing.start(requested).await
    }

    pub fn sharing_stop(&self, requested: Option<Vec<String>>) -> Result<usize> {
        self.sharing.stop(requested)
    }

    pub fn sharing_pause(&self, requested: Option<Vec<String>>) -> Result<usize> {
        self.sharing.pause(requested)
    }

    pub fn sharing_cancel(&self, requested: Option<Vec<String>>) -> Result<usize> {
        self.sharing.cancel(requested)
    }

    pub fn sharing_enable(
        &self,
        id: &str,
        mode: ItemMode,
        accept_license_risk: bool,
    ) -> Result<()> {
        self.sharing
            .enable(id, mode, accept_license_risk)
            .map(|_| ())
    }

    pub fn sharing_disable(&self, id: &str) -> Result<bool> {
        self.sharing.disable(id)
    }

    pub fn sharing_backfill(&self, requested: Option<Vec<String>>) -> Result<BackfillSummary> {
        self.sharing.backfill(requested)
    }

    pub fn sharing_reachability_reprobe(&self, requested: Option<Vec<String>>) -> usize {
        self.sharing.reprobe_reachability(requested)
    }

    pub fn sharing_reachability_cleanup(&self, requested: Option<Vec<String>>) -> usize {
        self.sharing.cleanup_reachability(requested)
    }

    fn active_job_conflict(&self, ids: &[String]) -> Option<String> {
        let requested_targets: Vec<String> = ids
            .iter()
            .filter_map(|id| self.sharing.target_for(id))
            .collect();
        let jobs = self.lock();
        for job in jobs.iter() {
            if !matches!(
                job.status,
                JobStatus::Queued | JobStatus::Running | JobStatus::Paused
            ) {
                continue;
            }
            if !matches!(job.kind.as_str(), "download" | "verify" | "import") {
                continue;
            }
            let import_id = job.params.get("id").and_then(Value::as_str);
            let job_target = job.params.get("target").and_then(Value::as_str);
            let conflict = job
                .item_ids
                .iter()
                .any(|id| ids.iter().any(|wanted| wanted == id))
                || import_id
                    .map(|id| ids.iter().any(|wanted| wanted == id))
                    .unwrap_or(false)
                || job_target
                    .map(|target| requested_targets.iter().any(|wanted| wanted == target))
                    .unwrap_or(false);
            if conflict {
                return Some(format!(
                    "job {} ({}) is already active for a conflicting item",
                    job.id, job.kind
                ));
            }
        }
        None
    }

    pub fn enqueue(
        &self,
        kind: &str,
        item_ids: Vec<String>,
        params: Value,
        title: Option<String>,
    ) -> Result<Job> {
        if !matches!(
            kind,
            "download" | "verify" | "index" | "docs" | "import_scan" | "import"
        ) {
            return Err(anyhow!("unsupported job kind: {kind}"));
        }
        if matches!(kind, "download" | "verify") && item_ids.is_empty() {
            return Err(anyhow!("no items selected"));
        }
        if kind == "docs" && item_ids.is_empty() {
            return Err(anyhow!("no items to document"));
        }
        if kind == "import_scan" && params.get("path").and_then(|v| v.as_str()).is_none() {
            return Err(anyhow!("missing path for scan"));
        }
        if matches!(kind, "download" | "verify" | "import") {
            let mut ids = item_ids.clone();
            if kind == "import" {
                if let Some(id) = params.get("id").and_then(Value::as_str) {
                    ids.push(id.to_string());
                }
            }
            if let Some(active) = self.sharing.conflicting_item(&ids) {
                return Err(anyhow!(
                    "an active sharing session or metadata download for {active} blocks this job; stop it before queueing"
                ));
            }
            if let Some(target) = params.get("target").and_then(Value::as_str) {
                if let Some(active) = self.sharing.active_target_conflict(target) {
                    return Err(anyhow!(
                        "a sharing session or metadata download for {active} already uses target {target}"
                    ));
                }
            }
        }
        let created = Local::now();
        let id = format!(
            "job-{}-{:04}",
            created.format("%Y%m%d-%H%M%S"),
            JOB_COUNTER.fetch_add(1, Ordering::SeqCst) % 10_000
        );
        let log_dir = self.state_dir.join("logs");
        std::fs::create_dir_all(&log_dir)
            .with_context(|| format!("cannot create {}", log_dir.display()))?;
        let log_path = log_dir.join(format!("{id}.log"));
        let default_title = match kind {
            "download" if item_ids.len() == 1 => format!("Download {}", item_ids[0]),
            "download" => format!("Download of {} items", item_ids.len()),
            "verify" if item_ids.len() == 1 => format!("Verification {}", item_ids[0]),
            "verify" => format!("Verification of {} items", item_ids.len()),
            "index" => "Index rebuild".to_string(),
            "docs" if item_ids.len() == 1 => format!("Documentation {}", item_ids[0]),
            "docs" => format!("Documentation for {} items", item_ids.len()),
            "import_scan" => "Local source scan".to_string(),
            "import" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or("");
                let mode = params
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("import");
                if id.is_empty() {
                    format!("Local import ({mode})")
                } else {
                    format!("Import {id} ({mode})")
                }
            }
            _ => kind.to_string(),
        };
        let job = Job {
            id: id.clone(),
            kind: kind.to_string(),
            title: title.unwrap_or(default_title),
            status: JobStatus::Queued,
            created_at: created.to_rfc3339(),
            started_at: String::new(),
            finished_at: String::new(),
            item_ids,
            params,
            log_path: log_path.display().to_string(),
            pid: None,
            exit_code: None,
            stage: "queued".to_string(),
            message: String::new(),
            progress: None,
            result: None,
        };
        {
            let mut jobs = self.lock();
            jobs.push(job.clone());
            if jobs.len() > 200 {
                let excess = jobs.len() - 200;
                let mut removed = 0;
                jobs.retain(|entry| {
                    if removed < excess
                        && matches!(
                            entry.status,
                            JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled
                        )
                    {
                        removed += 1;
                        false
                    } else {
                        true
                    }
                });
            }
            self.persist_locked(&jobs);
        }
        self.notify.notify_one();
        info!(job = %id, kind, "job queued");
        Ok(job)
    }

    fn claim_next(&self) -> Option<Job> {
        let mut jobs = self.lock();
        let position = jobs
            .iter()
            .position(|job| job.status == JobStatus::Queued)?;
        let job = {
            let job = &mut jobs[position];
            job.status = JobStatus::Running;
            job.started_at = now_rfc();
            job.stage = "starting".to_string();
            job.message = "preparing".to_string();
            job.pid = None;
            job.exit_code = None;
            job.clone()
        };
        self.persist_locked(&jobs);
        info!(job = %job.id, kind = %job.kind, "job started");
        Some(job)
    }

    pub fn pause(&self, id: &str) -> Result<()> {
        let pid: Option<u32>;
        let native: bool;
        {
            let mut jobs = self.lock();
            let job = jobs
                .iter_mut()
                .find(|job| job.id == id)
                .ok_or_else(|| anyhow!("job not found"))?;
            if !matches!(job.status, JobStatus::Running | JobStatus::Queued) {
                return Err(anyhow!("job is not running"));
            }
            if job.status == JobStatus::Running
                && !matches!(job.kind.as_str(), "download" | "verify")
            {
                return Err(anyhow!("this job kind cannot be paused"));
            }
            pid = job.pid;
            native = job.status == JobStatus::Running && pid.is_none();
            job.status = JobStatus::Paused;
            job.stage = "paused".to_string();
            job.message = "stopped; resume to continue".to_string();
            job.finished_at = now_rfc();
            self.persist_locked(&jobs);
        }
        if let Some(pid) = pid {
            kill_pid(pid);
        }
        if native {
            self.stop_native(id);
        }
        Ok(())
    }

    pub fn resume(&self, id: &str) -> Result<()> {
        {
            let mut jobs = self.lock();
            let job = jobs
                .iter_mut()
                .find(|job| job.id == id)
                .ok_or_else(|| anyhow!("job not found"))?;
            if job.status != JobStatus::Paused {
                return Err(anyhow!("only a paused job can resume"));
            }
            job.status = JobStatus::Queued;
            job.stage = "queued".to_string();
            job.message = "resume requested".to_string();
            job.finished_at.clear();
            job.exit_code = None;
            job.pid = None;
            self.persist_locked(&jobs);
        }
        self.notify.notify_one();
        Ok(())
    }

    pub fn retry(&self, id: &str) -> Result<Job> {
        let source = self.get(id).ok_or_else(|| anyhow!("job not found"))?;
        self.enqueue(
            &source.kind,
            source.item_ids.clone(),
            source.params.clone(),
            Some(format!("{} (retry)", source.title)),
        )
    }

    pub fn cancel(&self, id: &str) -> Result<()> {
        let pid: Option<u32>;
        let native: bool;
        {
            let mut jobs = self.lock();
            let job = jobs
                .iter_mut()
                .find(|job| job.id == id)
                .ok_or_else(|| anyhow!("job not found"))?;
            if matches!(
                job.status,
                JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled
            ) {
                return Err(anyhow!("job has already finished"));
            }
            pid = job.pid;
            native = job.status == JobStatus::Running && pid.is_none();
            job.status = JobStatus::Cancelled;
            job.stage = "cancelled".to_string();
            job.message = "cancelled by the user".to_string();
            job.finished_at = now_rfc();
            job.pid = None;
            self.persist_locked(&jobs);
        }
        if let Some(pid) = pid {
            kill_pid(pid);
        }
        if native {
            self.stop_native(id);
        }
        Ok(())
    }

    fn stop_native(&self, id: &str) {
        let tokens = self
            .cancellations
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(token) = tokens.get(id) {
            token.store(true, Ordering::SeqCst);
        }
    }

    pub async fn rebuild_index(&self) -> Result<ArchiveIndex> {
        let config = self.config.clone();
        let built = tokio::task::spawn_blocking(move || -> Result<ArchiveIndex> {
            let index = build(&config)?;
            write_cache(&index, &config.server.cache)?;
            Ok(index)
        })
        .await
        .context("index task terminated")??;
        *self.index.write().await = Arc::new(built.clone());
        Ok(built)
    }

    async fn run(self: &Arc<Self>, job: Job) {
        let outcome = match job.kind.as_str() {
            "download" => self.run_native_engine(&job, true).await,
            "verify" => self.run_native_engine(&job, false).await,
            "index" => self.run_index(&job).await,
            "docs" => self.run_docs(&job).await,
            "import_scan" => self.run_scan(&job).await,
            "import" => self.run_import(&job).await,
            _ => Outcome::Failed("unsupported job kind".to_string()),
        };
        self.finish(&job.id, outcome).await;
    }

    async fn run_native_engine(self: &Arc<Self>, job: &Job, download: bool) -> Outcome {
        let control = self.control.read().await.clone();
        let volume = job
            .params
            .get("volume")
            .and_then(|v| v.as_str())
            .unwrap_or_else(|| {
                self.config
                    .volumes
                    .first()
                    .map(|v| v.id.as_str())
                    .unwrap_or("")
            })
            .to_string();
        if self.config.volume(&volume).is_none() {
            return Outcome::Failed(format!("volume {volume} not configured"));
        }
        if let Some(volume_cfg) = self.config.volume(&volume) {
            if !volume_cfg.root.is_dir() {
                return Outcome::Failed(format!(
                    "volume {} is not available: {} is not a directory",
                    volume_cfg.id,
                    volume_cfg.root.display()
                ));
            }
            if download && volume_cfg.read_only {
                return Outcome::Failed(format!("volume {} is read-only", volume_cfg.id));
            }
        }
        let log_path = PathBuf::from(&job.log_path);
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        append_log(
            &log_path,
            &format!(
                "\n=== Arca {} ===\nengine: rust\nvolume: {}\nitem: {}\n\n",
                now_rfc(),
                volume,
                job.item_ids.join(", ")
            ),
        );

        let token = Arc::new(AtomicBool::new(false));
        self.cancellations
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(job.id.clone(), token.clone());
        if let Some(outcome) = self.interrupted_outcome(&job.id) {
            self.forget_native(&job.id);
            return outcome;
        }

        let result = if download {
            self.run_native_download(job, &control, &volume, &log_path, token)
                .await
        } else {
            self.run_native_verify(job, &volume, &log_path, token).await
        };
        self.forget_native(&job.id);

        match result {
            Ok(outcome) => outcome,
            Err(err) => {
                if let Some(outcome) = self.interrupted_outcome(&job.id) {
                    outcome
                } else {
                    append_log(&log_path, &format!("ERROR: {err:#}\n"));
                    Outcome::Failed(format!("{err:#}"))
                }
            }
        }
    }

    fn forget_native(&self, id: &str) {
        self.cancellations
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(id);
    }

    fn interrupted_outcome(&self, id: &str) -> Option<Outcome> {
        match self.get(id).map(|job| job.status) {
            Some(JobStatus::Paused) => Some(Outcome::Paused),
            Some(JobStatus::Cancelled) => Some(Outcome::Cancelled),
            _ => None,
        }
    }

    async fn run_native_download(
        self: &Arc<Self>,
        job: &Job,
        control: &Control,
        volume: &str,
        log_path: &Path,
        token: Arc<AtomicBool>,
    ) -> Result<Outcome> {
        let total_items = job.item_ids.len();
        self.update(&job.id, |entry| {
            entry.stage = "download".to_string();
            entry.message = format!("preparing {total_items} items");
            entry.progress = Some(Progress {
                done: 0,
                total: total_items.max(1),
                unit: "items".to_string(),
                bytes_done: 0,
                bytes_total: 0,
            });
        });
        let options = DownloadOptions {
            selection: SelectionOptions {
                tier: "all".to_string(),
                only: job.item_ids.clone(),
                kind: None,
                category: None,
                include_optional: true,
            },
            volume: Some(volume.to_string()),
            force: param_bool(&job.params, "force"),
            update: param_bool(&job.params, "update"),
            dry_run: false,
            jobs: Some(control.engine.download_jobs.clamp(1, 32)),
            reserve_gb: Some(control.engine.reserve_gb.max(0.0)),
            hf_endpoint: Some(control.hf_endpoint(self.config.as_ref())),
            hf_token: control.hf_token(self.config.as_ref()),
            cancel: Some(token),
        };

        let manager = self.clone();
        let id = job.id.clone();
        let log = log_path.to_path_buf();
        let state = Arc::new(Mutex::new(ProgressLogState::new()));
        let progress: ProgressFn = Arc::new(move |update: FileProgress| {
            let phase = update.phase;
            let pct = (update.bytes_done.min(update.bytes_total) * 100)
                .checked_div(update.bytes_total)
                .map(|value| value as i32)
                .unwrap_or(100);
            let should_update = {
                let mut state = state.lock().unwrap_or_else(|poison| poison.into_inner());
                let completed = update.files_done > state.logged_done;
                let changed = state.path != update.path;
                let crossed = pct >= 100 || state.pct < 0 || pct - state.pct >= 25;
                if phase == "resume" {
                    append_log(
                        &log,
                        &format!(
                            "  resuming: {} of {} already on disk\n",
                            human_bytes(update.bytes_done),
                            human_bytes(update.bytes_total)
                        ),
                    );
                    state.path = update.path.clone();
                    state.pct = pct;
                } else if phase == "hash" {
                    if crossed {
                        append_log(&log, &format!("  checking {} ({}%)\n", update.path, pct));
                        state.path = update.path.clone();
                        state.pct = pct;
                    }
                } else if completed || changed || crossed {
                    if pct >= 100 && !update.path.is_empty() {
                        append_log(
                            &log,
                            &format!(
                                "  [file {}/{}] {} (100%)\n",
                                update.files_done, update.files_total, update.path
                            ),
                        );
                    } else if !update.path.is_empty() {
                        append_log(&log, &format!("  {} ({}%)\n", update.path, pct));
                    }
                    state.logged_done = update.files_done;
                    state.path = update.path.clone();
                    state.pct = pct;
                }
                let due = phase == "resume"
                    || state.last_update.elapsed() >= Duration::from_secs(2)
                    || completed
                    || update.files_done >= update.files_total;
                if due {
                    state.last_update = Instant::now();
                }
                due
            };
            if !should_update {
                return;
            }
            manager.update(&id, |entry| {
                if entry.status != JobStatus::Running {
                    return;
                }
                if phase == "hash" {
                    entry.stage = "download".to_string();
                    entry.message =
                        crate::llm::truncate(&format!("checking {} ({}%)", update.path, pct), 180);
                    return;
                }
                entry.stage = "download".to_string();
                entry.message = if update.path.is_empty() {
                    if phase == "resume" {
                        format!(
                            "resuming: {} of {} already on disk",
                            human_bytes(update.bytes_done),
                            human_bytes(update.bytes_total)
                        )
                    } else {
                        format!("{} transferred", human_bytes(update.bytes_done))
                    }
                } else {
                    crate::llm::truncate(&format!("{} ({}%)", update.path, pct), 180)
                };
                entry.progress = Some(Progress {
                    done: update.files_done,
                    total: update.files_total.max(1),
                    unit: "files".to_string(),
                    bytes_done: update.bytes_done,
                    bytes_total: update.bytes_total,
                });
            });
        });

        let report = engine::download(&self.config, &options, progress).await?;
        append_log(
            log_path,
            &format!(
                "\nDownload: {} completed, {} skipped, {} failed, {} transferred\n",
                report.done,
                report.skipped,
                report.failed,
                human_bytes(report.bytes)
            ),
        );
        for (item_id, error) in &report.errors {
            append_log(log_path, &format!("  [ERROR] {item_id}: {error}\n"));
        }
        if let Some(outcome) = self.interrupted_outcome(&job.id) {
            return Ok(outcome);
        }
        self.update(&job.id, |entry| {
            entry.progress = Some(Progress {
                done: total_items,
                total: total_items.max(1),
                unit: "items".to_string(),
                bytes_done: 0,
                bytes_total: 0,
            });
        });
        if report.failed > 0 {
            let first = report
                .errors
                .first()
                .map(|(item_id, error)| format!("{item_id}: {error}"))
                .unwrap_or_default();
            return Ok(Outcome::Failed(format!(
                "{} failed downloads: {}",
                report.failed,
                crate::llm::truncate(&first, 300)
            )));
        }
        Ok(Outcome::Done(json!({
            "engine": "rust",
            "done": report.done,
            "skipped": report.skipped,
            "failed": report.failed,
            "bytes": report.bytes,
            "human": human_bytes(report.bytes),
            "log": job.log_path,
        })))
    }

    async fn run_native_verify(
        self: &Arc<Self>,
        job: &Job,
        volume: &str,
        log_path: &Path,
        token: Arc<AtomicBool>,
    ) -> Result<Outcome> {
        let total_items = job.item_ids.len();
        self.update(&job.id, |entry| {
            entry.stage = "verify".to_string();
            entry.message = format!("preparing {total_items} items");
            entry.progress = Some(Progress {
                done: 0,
                total: total_items.max(1),
                unit: "items".to_string(),
                bytes_done: 0,
                bytes_total: 0,
            });
        });
        let manager = self.clone();
        let id = job.id.clone();
        let log = log_path.to_path_buf();
        let done = Arc::new(AtomicUsize::new(0));
        let progress = Arc::new(move |item: &VerifyItem| {
            let line = if item.errors.is_empty() {
                format!(
                    "  [OK] {}: {} files, {}",
                    item.id,
                    item.files,
                    human_bytes(item.bytes)
                )
            } else {
                format!(
                    "  [ERROR] {}: {} ({} files, {})",
                    item.id,
                    item.errors.first().cloned().unwrap_or_default(),
                    item.files,
                    human_bytes(item.bytes)
                )
            };
            append_log(&log, &format!("{line}\n"));
            let current = done.fetch_add(1, Ordering::SeqCst) + 1;
            let message = crate::llm::truncate(line.trim_start(), 180);
            manager.update(&id, |entry| {
                if entry.status != JobStatus::Running {
                    return;
                }
                entry.stage = "verify".to_string();
                entry.message = message;
                entry.progress = Some(Progress {
                    done: current,
                    total: total_items.max(1),
                    unit: "items".to_string(),
                    bytes_done: 0,
                    bytes_total: 0,
                });
            });
        });
        let options = VerifyOptions {
            ids: job.item_ids.clone(),
            hash: param_bool(&job.params, "hash"),
            volume: Some(volume.to_string()),
            cancel: Some(token),
            progress: Some(progress),
        };
        let report = engine::verify_with_options(&self.config, &options).await?;
        append_log(
            log_path,
            &format!(
                "\nVerification: {} files, {}{}\n",
                report.files,
                human_bytes(report.bytes),
                if report.errors > 0 {
                    format!(", {} errors", report.errors)
                } else if param_bool(&job.params, "hash") {
                    ", SHA256 verified".to_string()
                } else {
                    String::new()
                }
            ),
        );
        if let Some(outcome) = self.interrupted_outcome(&job.id) {
            return Ok(outcome);
        }
        if report.errors > 0 {
            return Ok(Outcome::Failed(format!(
                "verification finished with {} errors",
                report.errors
            )));
        }
        Ok(Outcome::Done(json!({
            "engine": "rust",
            "files": report.files,
            "bytes": report.bytes,
            "errors": report.errors,
            "hashed": param_bool(&job.params, "hash"),
            "log": job.log_path,
        })))
    }

    async fn run_index(&self, job: &Job) -> Outcome {
        let log_path = PathBuf::from(&job.log_path);
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        append_log(
            &log_path,
            &format!("\n=== Arca index ===\n{}\n\n", now_rfc()),
        );
        if let Some(outcome) = self.interrupted_outcome(&job.id) {
            return outcome;
        }
        self.update(&job.id, |entry| {
            entry.stage = "index".to_string();
            entry.message = "reading manifests and locks".to_string();
        });
        match self.rebuild_index().await {
            Ok(index) => {
                append_log(
                    &log_path,
                    &format!(
                        "Index: {} items, {} complete, {}\n",
                        index.items.len(),
                        index.complete_count(),
                        human_bytes(index.total_bytes_complete())
                    ),
                );
                if let Some(outcome) = self.interrupted_outcome(&job.id) {
                    return outcome;
                }
                Outcome::Done(json!({
                    "items": index.items.len(),
                    "complete": index.complete_count(),
                    "bytes": index.total_bytes_complete(),
                    "human": human_bytes(index.total_bytes_complete()),
                }))
            }
            Err(err) => {
                append_log(&log_path, &format!("ERROR: {err:#}\n"));
                if let Some(outcome) = self.interrupted_outcome(&job.id) {
                    outcome
                } else {
                    Outcome::Failed(format!("index not updated: {err:#}"))
                }
            }
        }
    }

    async fn run_docs(self: &Arc<Self>, job: &Job) -> Outcome {
        let langs = doc_langs(&job.params);
        let only_missing = param_bool(&job.params, "only_missing");
        let archive = self.index.read().await.clone();
        let pending = docs::pending_signatures(&self.config);
        let in_flight = self.active_docs_variants(Some(job.id.as_str()));
        let mut variants = Vec::new();
        let mut skipped = 0usize;
        for item_id in &job.item_ids {
            let signature = archive
                .items
                .iter()
                .find(|item| &item.id == item_id)
                .map(docs::signature);
            let published = docs::published_langs(&self.config, item_id);
            for lang in &langs {
                let current_pending = signature.as_ref().is_some_and(|signature| {
                    pending
                        .get(&(item_id.clone(), lang.clone()))
                        .map(|stored| stored == signature)
                        .unwrap_or(false)
                });
                let active = in_flight.contains(&(item_id.clone(), lang.clone()));
                if only_missing
                    && (published.iter().any(|value| value == lang) || current_pending || active)
                {
                    skipped += 1;
                    continue;
                }
                variants.push((item_id.clone(), lang.clone()));
            }
        }
        let total = variants.len();
        let log_path = PathBuf::from(&job.log_path);
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        append_log(
            &log_path,
            &format!(
                "\n=== Arca documentation ===\n{}\nitems: {}\nlanguages: {}\n\n",
                now_rfc(),
                job.item_ids.join(", "),
                langs.join(", ")
            ),
        );
        if total == 0 {
            append_log(
                &log_path,
                &format!("Nothing to generate: {skipped} variants already published or pending.\n"),
            );
            self.update(&job.id, |entry| {
                entry.progress = Some(Progress {
                    done: 0,
                    total: 0,
                    unit: "variants".to_string(),
                    bytes_done: 0,
                    bytes_total: 0,
                });
            });
            return Outcome::Done(json!({
                "proposals": [],
                "errors": [],
                "generated": 0,
                "skipped": skipped,
                "langs": langs,
            }));
        }
        let mut proposals = Vec::new();
        let mut errors = Vec::new();
        let mut done = 0usize;
        for (item_id, lang) in &variants {
            if let Some(outcome) = self.interrupted_outcome(&job.id) {
                append_log(
                    &log_path,
                    &format!(
                        "Stopped after {done}/{total} variants: job is paused or cancelled.\n"
                    ),
                );
                return outcome;
            }
            self.update(&job.id, |entry| {
                entry.stage = format!("documentation {}/{} ({lang})", done + 1, total);
                entry.message = item_id.clone();
                entry.progress = Some(Progress {
                    done,
                    total,
                    unit: "variants".to_string(),
                    bytes_done: 0,
                    bytes_total: 0,
                });
            });
            let control = self.control.read().await.clone();
            let archive = self.index.read().await.clone();
            match docs::generate(&control, &self.config, &archive, item_id, lang).await {
                Ok(proposal) => {
                    append_log(
                        &log_path,
                        &format!(
                            "[{lang}] {item_id}: proposal {} ({})\n",
                            proposal.id, proposal.status
                        ),
                    );
                    proposals.push(json!({
                        "item_id": proposal.item_id,
                        "proposal_id": proposal.id,
                        "lang": proposal.lang,
                        "status": proposal.status,
                        "warnings": proposal.validation.get("warnings").cloned().unwrap_or(json!([])),
                    }))
                }
                Err(err) => {
                    append_log(&log_path, &format!("[{lang}] {item_id}: ERROR: {err:#}\n"));
                    errors.push(format!("{item_id} [{lang}]: {err:#}"));
                }
            }
            done += 1;
            self.update(&job.id, |entry| {
                entry.progress = Some(Progress {
                    done,
                    total,
                    unit: "variants".to_string(),
                    bytes_done: 0,
                    bytes_total: 0,
                });
            });
        }
        if let Some(outcome) = self.interrupted_outcome(&job.id) {
            append_log(
                &log_path,
                &format!("Stopped after {done}/{total} variants: job is paused or cancelled.\n"),
            );
            return outcome;
        }
        self.update(&job.id, |entry| {
            entry.progress = Some(Progress {
                done: total,
                total,
                unit: "variants".to_string(),
                bytes_done: 0,
                bytes_total: 0,
            });
        });
        append_log(
            &log_path,
            &format!(
                "Generated {} proposals, {} errors, {} skipped.\n",
                proposals.len(),
                errors.len(),
                skipped
            ),
        );
        if proposals.is_empty() && !errors.is_empty() {
            return Outcome::Failed(errors.join("\n"));
        }
        Outcome::Done(json!({
            "proposals": proposals,
            "errors": errors,
            "generated": proposals.len(),
            "skipped": skipped,
            "langs": langs,
        }))
    }

    async fn run_scan(&self, job: &Job) -> Outcome {
        let path = job
            .params
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let depth = job
            .params
            .get("depth")
            .and_then(|v| v.as_u64())
            .unwrap_or(4)
            .min(12) as usize;
        let max_entries = job
            .params
            .get("max_entries")
            .and_then(|v| v.as_u64())
            .unwrap_or(200_000)
            .min(2_000_000) as usize;
        let log_path = PathBuf::from(&job.log_path);
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        append_log(
            &log_path,
            &format!(
                "\n=== Arca source scan ===\n{}\npath: {path}\ndepth: {depth}\nmax entries: {max_entries}\n\n",
                now_rfc()
            ),
        );
        if let Some(outcome) = self.interrupted_outcome(&job.id) {
            return outcome;
        }
        self.update(&job.id, |entry| {
            entry.stage = "scan".to_string();
            entry.message = path.clone();
        });
        let scanned =
            tokio::task::spawn_blocking(move || scan::scan(Path::new(&path), depth, max_entries))
                .await;
        match scanned {
            Ok(Ok(value)) => {
                let candidates = value
                    .get("candidates")
                    .and_then(|v| v.as_array())
                    .map(|v| v.len())
                    .unwrap_or(0);
                append_log(&log_path, &format!("Candidates: {candidates}\n"));
                if let Some(outcome) = self.interrupted_outcome(&job.id) {
                    return outcome;
                }
                self.update(&job.id, |entry| {
                    entry.message = format!("{candidates} candidates found");
                });
                Outcome::Done(value)
            }
            Ok(Err(err)) => {
                append_log(&log_path, &format!("ERROR: {err:#}\n"));
                Outcome::Failed(format!("{err:#}"))
            }
            Err(err) => {
                append_log(&log_path, &format!("ERROR: scan interrupted: {err}\n"));
                Outcome::Failed(format!("scan interrupted: {err}"))
            }
        }
    }

    async fn run_import(self: &Arc<Self>, job: &Job) -> Outcome {
        let source = job
            .params
            .get("source")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let id = job
            .params
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let mode = match ImportMode::parse(
            job.params
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("adopt"),
        ) {
            Ok(mode) => mode,
            Err(err) => return Outcome::Failed(format!("{err:#}")),
        };
        let options = ImportOptions {
            volume: job
                .params
                .get("volume")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .filter(|value| !value.trim().is_empty()),
            source: PathBuf::from(&source),
            target: job
                .params
                .get("target")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .filter(|value| !value.trim().is_empty()),
            id,
            kind: job
                .params
                .get("kind")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            repo: job
                .params
                .get("repo")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            tier: job
                .params
                .get("tier")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            mode,
        };
        let dry_run = param_bool(&job.params, "dry_run");
        let force = param_bool(&job.params, "force");
        let log_path = PathBuf::from(&job.log_path);
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        append_log(
            &log_path,
            &format!(
                "\n=== Arca import ===\n{}\nkind: {}\nmode: {}\nsource: {}\ntarget: {}\n\n",
                now_rfc(),
                options.kind.as_deref().unwrap_or("manual"),
                mode.label(),
                source,
                options.target.as_deref().unwrap_or("(adopt)"),
            ),
        );
        let token = Arc::new(AtomicBool::new(false));
        self.cancellations
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(job.id.clone(), token.clone());
        if let Some(outcome) = self.interrupted_outcome(&job.id) {
            self.forget_native(&job.id);
            return outcome;
        }
        self.update(&job.id, |entry| {
            entry.stage = if dry_run {
                "preview".to_string()
            } else {
                "hashing".to_string()
            };
            entry.message = format!("{} · {}", mode.label(), source);
            entry.progress = Some(Progress {
                done: 0,
                total: 0,
                unit: "files".to_string(),
                bytes_done: 0,
                bytes_total: 0,
            });
        });
        let config = self.config.clone();
        let config_path = self.config_path.clone();
        let cancel = token.clone();
        let manager = self.clone();
        let job_id = job.id.clone();
        let log_progress = log_path.clone();
        let log = log_path.clone();
        let state = Arc::new(Mutex::new(ImportLogState::new()));
        let progress: Arc<dyn Fn(import::ImportProgress) + Send + Sync> = Arc::new(move |update| {
            let pct = update
                .bytes_done
                .min(update.bytes_total)
                .saturating_mul(100)
                .checked_div(update.bytes_total)
                .or_else(|| {
                    update
                        .files_done
                        .min(update.files_total)
                        .saturating_mul(100)
                        .checked_div(update.files_total)
                        .map(|value| value as u64)
                })
                .unwrap_or(0) as i32;
            let should_update = {
                let mut state = state.lock().unwrap_or_else(|poison| poison.into_inner());
                let phase_changed = state.phase != update.phase;
                let file_completed = update.files_done > state.files_done;
                let finished = update.bytes_total > 0
                    && update.bytes_done >= update.bytes_total
                    && update.files_done >= update.files_total;
                let due = phase_changed
                    || file_completed
                    || finished
                    || state.last_update.elapsed() >= Duration::from_secs(1);
                if due {
                    state.phase = update.phase;
                    state.files_done = update.files_done;
                    state.last_update = Instant::now();
                    if (phase_changed || file_completed)
                        && !update.path.is_empty()
                        && update.files_done > 0
                    {
                        append_log(
                            &log_progress,
                            &format!(
                                "  [{} {}/{}] {} ({}%)\n",
                                update.phase,
                                update.files_done,
                                update.files_total,
                                update.path,
                                pct
                            ),
                        );
                    }
                }
                due
            };
            if !should_update {
                return;
            }
            manager.update(&job_id, |entry| {
                if entry.status != JobStatus::Running {
                    return;
                }
                entry.stage = import_stage(update.phase).to_string();
                entry.message = if update.path.is_empty() {
                    format!("{} / {} files", update.files_done, update.files_total)
                } else {
                    crate::llm::truncate(&format!("{} ({}%)", update.path, pct), 180)
                };
                entry.progress = Some(Progress {
                    done: update.files_done,
                    total: update.files_total.max(1),
                    unit: "files".to_string(),
                    bytes_done: update.bytes_done,
                    bytes_total: update.bytes_total,
                });
            });
        });
        let planned = tokio::task::spawn_blocking(move || -> Result<Value> {
            let check = || cancel.load(Ordering::SeqCst);
            let plan = import::plan_import_with_progress(
                &config,
                &config_path,
                &options,
                &check,
                progress.as_ref(),
            )?;
            let sample: Vec<Value> = plan
                .files
                .iter()
                .take(20)
                .map(|file| json!({ "path": file.path, "size": file.size }))
                .collect();
            let summary = json!({
                "id": plan.id,
                "target": plan.target,
                "volume": plan.volume,
                "source": plan.source,
                "mode": plan.mode,
                "kind": plan.kind,
                "repo": plan.repo,
                "commit": plan.commit,
                "revision": plan.revision,
                "tier": plan.tier,
                "files": plan.files.len(),
                "bytes": plan.total_bytes,
                "duplicate_of": plan.duplicate_of,
                "existing_item": plan.existing_item,
                "source_archive": plan.source_archive,
                "file_sample": sample,
            });
            if dry_run {
                append_log(
                    &log,
                    &format!(
                        "Preview: {} files, {}\n",
                        plan.files.len(),
                        crate::index::human_bytes(plan.total_bytes)
                    ),
                );
                return Ok(json!({ "dry_run": true, "plan": summary }));
            }
            let result = if plan.mode == ImportMode::Move {
                // After the first rename, move is no longer atomic: canceling it
                // would leave the source half-finished. Once started, it runs to completion.
                import::apply_import_with_progress(
                    &config,
                    &plan,
                    force,
                    &|| false,
                    progress.as_ref(),
                )?
            } else {
                import::apply_import_with_progress(
                    &config,
                    &plan,
                    force,
                    &check,
                    progress.as_ref(),
                )?
            };
            append_log(
                &log,
                &format!(
                    "\nImport complete: {} files, {} copied, {} moved, {} reused, {} objects, {}.\n",
                    result.files,
                    result.copied,
                    result.moved,
                    result.reused,
                    result.object_sourced,
                    crate::index::human_bytes(result.bytes)
                ),
            );
            Ok(json!({ "dry_run": false, "plan": summary, "result": result }))
        })
        .await;
        self.forget_native(&job.id);
        let mut payload = match planned {
            Ok(Ok(value)) => value,
            Ok(Err(err)) => {
                if let Some(outcome) = self.interrupted_outcome(&job.id) {
                    return outcome;
                }
                let message = format!("{err:#}");
                append_log(&log_path, &format!("ERROR: {message}\n"));
                return Outcome::Failed(message);
            }
            Err(err) => {
                if let Some(outcome) = self.interrupted_outcome(&job.id) {
                    return outcome;
                }
                let message = format!("import interrupted: {err}");
                append_log(&log_path, &format!("ERROR: {message}\n"));
                return Outcome::Failed(message);
            }
        };
        if !dry_run {
            self.update(&job.id, |entry| {
                entry.stage = "index".to_string();
                entry.message = "updating index".to_string();
            });
            if let Err(err) = self.rebuild_index().await {
                payload["index_warning"] = json!(format!("{err:#}"));
            }
        }
        Outcome::Done(payload)
    }

    async fn finish(&self, id: &str, outcome: Outcome) {
        let job = match self.get(id) {
            Some(job) => job,
            None => return,
        };
        let now = now_rfc();
        let (status, message, result) = match outcome {
            Outcome::Paused => {
                self.update(id, |entry| {
                    entry.status = JobStatus::Paused;
                    entry.pid = None;
                    entry.stage = "paused".to_string();
                    entry.finished_at = now;
                });
                return;
            }
            Outcome::Cancelled => {
                self.update(id, |entry| {
                    entry.status = JobStatus::Cancelled;
                    entry.pid = None;
                    entry.finished_at = now;
                    entry.stage = "cancelled".to_string();
                });
                return;
            }
            Outcome::Done(value) => (JobStatus::Done, "complete".to_string(), Some(value)),
            Outcome::Failed(err) => (JobStatus::Failed, err, None),
        };
        let mut final_message = message;
        let mut final_result = result;
        if final_result.is_none() {
            final_result = Some(json!({ "error": final_message }));
        }
        if let Some(message) = docs_partial_message(&job.kind, final_result.as_ref()) {
            final_message = message;
        }
        self.update(id, |entry| {
            if entry.status == JobStatus::Paused || entry.status == JobStatus::Cancelled {
                return;
            }
            entry.status = status.clone();
            entry.finished_at = now.clone();
            entry.stage = if status == JobStatus::Done {
                "complete".to_string()
            } else {
                "error".to_string()
            };
            entry.message = final_message.clone();
            entry.result = final_result.clone();
            entry.pid = None;
        });

        if job.kind == "download" && status == JobStatus::Done {
            match self.rebuild_index().await {
                Ok(index) => {
                    let count = index.complete_count();
                    info!("index updated after download: {count} complete");
                    self.enqueue_auto_docs(&job).await;
                }
                Err(err) => {
                    warn!("index not updated after download: {err:#}");
                    self.update(id, |entry| {
                        entry.message =
                            format!("download complete, but index not updated: {err:#}");
                    });
                }
            }
        }
        final_message.clear();
    }

    async fn enqueue_auto_docs(&self, job: &Job) {
        let control = self.control.read().await.clone();
        if !control.docs.auto_generate || !control.tasks.docs.enabled {
            return;
        }
        let archive = self.index.read().await.clone();
        let pending = docs::pending_signatures(&self.config);
        let langs = if control.docs.languages.is_empty() {
            vec!["en".to_string()]
        } else {
            control.docs.languages.clone()
        };
        let already: Vec<String> = self
            .lock()
            .iter()
            .filter(|entry| {
                entry.kind == "docs"
                    && matches!(
                        entry.status,
                        JobStatus::Queued | JobStatus::Running | JobStatus::Paused
                    )
            })
            .flat_map(|entry| entry.item_ids.clone())
            .collect();
        let mut ids = Vec::new();
        for id in &job.item_ids {
            if already.contains(id) {
                continue;
            }
            let Some(item) = archive
                .items
                .iter()
                .find(|item| &item.id == id && item.complete)
            else {
                continue;
            };
            let published = docs::published_langs(&self.config, id);
            if !docs::variants_to_generate(item, &langs, &published, &pending).is_empty() {
                ids.push(id.clone());
            }
        }
        if ids.is_empty() {
            return;
        }
        if let Err(err) = self.enqueue(
            "docs",
            ids.clone(),
            json!({ "auto": true, "langs": langs, "only_missing": true }),
            Some("Automatic documentation".to_string()),
        ) {
            warn!("automatic documentation not queued: {err:#}");
        } else {
            info!(items = ids.len(), "automatic documentation queued");
        }
    }
}

struct ProgressLogState {
    logged_done: usize,
    path: String,
    pct: i32,
    last_update: Instant,
}

impl ProgressLogState {
    fn new() -> Self {
        Self {
            logged_done: 0,
            path: String::new(),
            pct: -1,
            last_update: Instant::now(),
        }
    }
}

struct ImportLogState {
    phase: &'static str,
    files_done: usize,
    last_update: Instant,
}

impl ImportLogState {
    fn new() -> Self {
        Self {
            phase: "",
            files_done: 0,
            last_update: Instant::now(),
        }
    }
}

fn import_stage(phase: &str) -> &'static str {
    match phase {
        "hash" => "hashing",
        "check" => "checking existing files",
        "copy" => "copying",
        "link" => "linking",
        "move" => "moving",
        "adopt" => "registering",
        "finalize" => "finalizing",
        _ => "import",
    }
}

fn param_bool(params: &Value, key: &str) -> bool {
    params.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn doc_langs(params: &Value) -> Vec<String> {
    let mut langs: Vec<String> = params
        .get("langs")
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .filter_map(docs::normalize_lang)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    docs::dedupe_langs(&mut langs);
    if langs.is_empty() {
        langs.push("en".to_string());
    }
    langs
}

fn append_log(path: &Path, text: &str) {
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(text.as_bytes());
    }
}

pub fn log_tail(path: &Path, lines: usize) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let window = 128 * 1024u64;
    let start = len.saturating_sub(window);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines.max(1))..].join("\n")
}

fn kill_pid(pid: u32) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .output();
    }
}

/// A documentation job can finish with some proposals and some per-item
/// errors. The status stays `Done`, but the message must not hide the errors.
fn docs_partial_message(kind: &str, result: Option<&Value>) -> Option<String> {
    if kind != "docs" {
        return None;
    }
    let result = result?;
    let errors = result
        .get("errors")
        .and_then(Value::as_array)
        .map(|values| values.len())
        .unwrap_or(0);
    if errors == 0 {
        return None;
    }
    let generated = result.get("generated").and_then(Value::as_u64).unwrap_or(0);
    Some(format!("generated {generated} proposals, {errors} errors"))
}

fn docs_variants_in(jobs: &[Job], exclude: Option<&str>) -> HashSet<(String, String)> {
    let mut variants = HashSet::new();
    for job in jobs.iter().filter(|job| {
        job.kind == "docs"
            && matches!(job.status, JobStatus::Queued | JobStatus::Running)
            && Some(job.id.as_str()) != exclude
    }) {
        let langs = doc_langs(&job.params);
        for id in &job.item_ids {
            for lang in &langs {
                variants.insert((id.clone(), lang.clone()));
            }
        }
    }
    variants
}

fn now_rfc() -> String {
    Local::now().to_rfc3339()
}

fn load_jobs(state_dir: &Path) -> Vec<Job> {
    let path = state_dir.join("jobs.json");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let raw = raw.trim_start_matches('\u{feff}');
    serde_json::from_str(raw).unwrap_or_else(|err| {
        warn!("invalid jobs.json: {err}");
        Vec::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs_job(id: &str, status: JobStatus, items: &[&str], langs: &[&str]) -> Job {
        Job {
            id: id.to_string(),
            kind: "docs".to_string(),
            title: "Documentation".to_string(),
            status,
            created_at: String::new(),
            started_at: String::new(),
            finished_at: String::new(),
            item_ids: items.iter().map(|id| (*id).to_string()).collect(),
            params: json!({ "langs": langs }),
            log_path: String::new(),
            pid: None,
            exit_code: None,
            stage: String::new(),
            message: String::new(),
            progress: None,
            result: None,
        }
    }

    #[test]
    fn docs_partial_result_reports_generated_and_errors() {
        assert_eq!(
            docs_partial_message(
                "docs",
                Some(&json!({ "generated": 3, "errors": ["a", "b"] }))
            ),
            Some("generated 3 proposals, 2 errors".to_string())
        );
        assert_eq!(
            docs_partial_message("docs", Some(&json!({ "generated": 3 }))),
            None
        );
        assert_eq!(
            docs_partial_message(
                "download",
                Some(&json!({ "generated": 0, "errors": ["x"] }))
            ),
            None
        );
        assert_eq!(docs_partial_message("docs", None), None);
    }

    #[test]
    fn active_docs_variants_ignore_finished_jobs_and_the_caller() {
        let jobs = vec![
            docs_job("a", JobStatus::Running, &["one"], &["en", "it"]),
            docs_job("b", JobStatus::Queued, &["two"], &["en"]),
            docs_job("c", JobStatus::Done, &["three"], &["en"]),
            docs_job("d", JobStatus::Paused, &["four"], &["en"]),
        ];

        let others = docs_variants_in(&jobs, Some("a"));
        assert!(!others.contains(&("one".to_string(), "en".to_string())));
        assert!(others.contains(&("two".to_string(), "en".to_string())));
        assert!(!others.contains(&("three".to_string(), "en".to_string())));
        assert!(!others.contains(&("four".to_string(), "en".to_string())));

        let all = docs_variants_in(&jobs, None);
        assert!(all.contains(&("one".to_string(), "en".to_string())));
        assert!(all.contains(&("one".to_string(), "it".to_string())));
        assert_eq!(all.len(), 3);
    }
}
