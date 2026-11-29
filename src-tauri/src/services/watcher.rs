//! File-watch event control plane.
//!
//! This module deliberately keeps the OS watcher adapter behind [`WatchBackend`].
//! The core is deterministic and source-neutral: it validates event paths,
//! coalesces bursts, applies rate limits, and schedules read-only index refreshes.
//! A `notify` adapter and AppState wiring are left to the final integration task.

use crate::domain::workspace::WorkspaceRoot;
use crate::security::workspace_path::is_link_like;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchSettings {
    pub enabled: bool,
    pub debounce: Duration,
    pub max_delay: Duration,
    pub min_refresh_interval: Duration,
    pub max_events_per_batch: usize,
    pub max_projects_per_refresh: usize,
    /// Reserved for the settings UI and later platform power integration.
    pub pause_on_battery: bool,
    /// Reserved for application background policy.
    pub pause_in_background: bool,
}

impl Default for WatchSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            debounce: Duration::from_millis(350),
            max_delay: Duration::from_secs(3),
            min_refresh_interval: Duration::from_secs(1),
            max_events_per_batch: 2_000,
            max_projects_per_refresh: 64,
            pause_on_battery: false,
            pause_in_background: false,
        }
    }
}

impl WatchSettings {
    pub fn validate(&self) -> Result<(), WatchError> {
        if self.debounce.is_zero() || self.max_delay < self.debounce {
            return Err(WatchError::InvalidSettings(
                "debounce must be non-zero and no greater than max_delay".to_owned(),
            ));
        }
        if self.max_events_per_batch == 0 || self.max_projects_per_refresh == 0 {
            return Err(WatchError::InvalidSettings(
                "watch batch limits must be greater than zero".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WatchEventKind {
    Create,
    Modify,
    Delete,
    Rename,
    Overflow,
    RootOffline,
    RootOnline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEvent {
    pub root_id: String,
    pub path: Option<PathBuf>,
    pub kind: WatchEventKind,
    pub observed_at: Instant,
}

impl WatchEvent {
    pub fn now(root_id: impl Into<String>, path: Option<PathBuf>, kind: WatchEventKind) -> Self {
        Self {
            root_id: root_id.into(),
            path,
            kind,
            observed_at: Instant::now(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RefreshReason {
    FilesChanged,
    EntryDeleted,
    EntryRenamed,
    WatchOverflow,
    RootRecovered,
    BatchLimitExceeded,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefreshScope {
    Projects(BTreeSet<PathBuf>),
    FullRoot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexRefreshRequest {
    pub root_id: String,
    pub scope: RefreshScope,
    pub reasons: BTreeSet<RefreshReason>,
    /// Watch is constrained to this operation class. Implementations must not
    /// turn these requests into sync, Git network, or push operations.
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchError {
    InvalidSettings(String),
    UnknownRoot(String),
    UnsafePath(PathBuf),
    Backend(String),
}

/// OS adapter boundary. Implementations must watch without following links and
/// return a handle whose `stop` terminates all owned threads/resources.
pub trait WatchBackend: Send + Sync {
    fn watch(
        &self,
        root: &WorkspaceRoot,
        events: mpsc::Sender<WatchEvent>,
    ) -> Result<Box<dyn WatchHandle>, WatchError>;
}

pub trait WatchHandle: Send {
    fn stop(&mut self);
}

/// Boundary to TODO 03's project indexer.
pub trait IndexRefreshSink: Send + Sync {
    fn schedule_read_only(&self, request: IndexRefreshRequest) -> Result<(), String>;
}

/// Boundary to TODO 07's resource locks. A busy root remains pending.
pub trait WatchResourceLocks: Send + Sync {
    fn try_acquire_index(&self, root_id: &str) -> Option<Box<dyn WatchResourceGuard>>;
}

pub trait WatchResourceGuard: Send {}
impl<T: Send> WatchResourceGuard for T {}

#[derive(Default)]
pub struct UnlockedWatchResources;

impl WatchResourceLocks for UnlockedWatchResources {
    fn try_acquire_index(&self, _root_id: &str) -> Option<Box<dyn WatchResourceGuard>> {
        Some(Box::new(()))
    }
}

#[derive(Debug)]
struct RootBurst {
    first: Instant,
    last: Instant,
    events: usize,
    full_rescan: bool,
    projects: BTreeSet<PathBuf>,
    reasons: BTreeSet<RefreshReason>,
}

pub struct WatchCoalescer {
    settings: WatchSettings,
    roots: HashMap<String, PathBuf>,
    bursts: HashMap<String, RootBurst>,
    offline: HashSet<String>,
    suspended: bool,
    last_emitted: HashMap<String, Instant>,
}

impl WatchCoalescer {
    pub fn new(
        settings: WatchSettings,
        roots: impl IntoIterator<Item = WorkspaceRoot>,
    ) -> Result<Self, WatchError> {
        settings.validate()?;
        let roots = roots
            .into_iter()
            .filter(|root| root.enabled)
            .map(|root| (root.id, root.path))
            .collect();
        Ok(Self {
            settings,
            roots,
            bursts: HashMap::new(),
            offline: HashSet::new(),
            suspended: false,
            last_emitted: HashMap::new(),
        })
    }

    pub fn ingest(&mut self, event: WatchEvent) -> Result<(), WatchError> {
        if !self.settings.enabled || self.suspended {
            return Ok(());
        }
        let root = self
            .roots
            .get(&event.root_id)
            .ok_or_else(|| WatchError::UnknownRoot(event.root_id.clone()))?;

        if event.kind == WatchEventKind::RootOffline {
            self.offline.insert(event.root_id);
            return Ok(());
        }
        if event.kind == WatchEventKind::RootOnline {
            if self.offline.remove(&event.root_id) {
                self.add_full_rescan(
                    &event.root_id,
                    event.observed_at,
                    RefreshReason::RootRecovered,
                );
            }
            return Ok(());
        }
        if self.offline.contains(&event.root_id) {
            return Ok(());
        }

        let project = match event.path {
            Some(ref path) => project_for_event(root, path)?,
            None => None,
        };
        let burst = self
            .bursts
            .entry(event.root_id)
            .or_insert_with(|| RootBurst {
                first: event.observed_at,
                last: event.observed_at,
                events: 0,
                full_rescan: false,
                projects: BTreeSet::new(),
                reasons: BTreeSet::new(),
            });
        burst.last = event.observed_at;
        burst.events += 1;

        match event.kind {
            WatchEventKind::Create | WatchEventKind::Modify => {
                burst.reasons.insert(RefreshReason::FilesChanged);
                if let Some(project) = project {
                    burst.projects.insert(project);
                } else {
                    burst.full_rescan = true;
                }
            }
            WatchEventKind::Delete => {
                burst.full_rescan = true;
                burst.reasons.insert(RefreshReason::EntryDeleted);
            }
            WatchEventKind::Rename => {
                burst.full_rescan = true;
                burst.reasons.insert(RefreshReason::EntryRenamed);
            }
            WatchEventKind::Overflow => {
                burst.full_rescan = true;
                burst.reasons.insert(RefreshReason::WatchOverflow);
            }
            WatchEventKind::RootOffline | WatchEventKind::RootOnline => unreachable!(),
        }
        if burst.events > self.settings.max_events_per_batch
            || burst.projects.len() > self.settings.max_projects_per_refresh
        {
            burst.full_rescan = true;
            burst.projects.clear();
            burst.reasons.insert(RefreshReason::BatchLimitExceeded);
        }
        Ok(())
    }

    /// Pauses event intake while the application or machine is suspended.
    pub fn suspend(&mut self) {
        self.suspended = true;
        self.bursts.clear();
    }

    /// Waking schedules one controlled rescan per enabled, currently-online root
    /// because native watcher buffers cannot be assumed complete across sleep.
    pub fn resume(&mut self, now: Instant) {
        if !self.suspended {
            return;
        }
        self.suspended = false;
        let roots = self.roots.keys().cloned().collect::<Vec<_>>();
        for root_id in roots {
            if !self.offline.contains(&root_id) {
                self.add_full_rescan(&root_id, now, RefreshReason::RootRecovered);
            }
        }
    }

    pub fn drain_ready(&mut self, now: Instant) -> Vec<IndexRefreshRequest> {
        let ready = self
            .bursts
            .iter()
            .filter_map(|(root_id, burst)| {
                let quiet = now.saturating_duration_since(burst.last) >= self.settings.debounce;
                let overdue = now.saturating_duration_since(burst.first) >= self.settings.max_delay;
                let rate_limited = self.last_emitted.get(root_id).is_some_and(|last| {
                    now.saturating_duration_since(*last) < self.settings.min_refresh_interval
                });
                ((quiet || overdue) && !rate_limited).then(|| root_id.clone())
            })
            .collect::<Vec<_>>();

        ready
            .into_iter()
            .filter_map(|root_id| {
                let burst = self.bursts.remove(&root_id)?;
                self.last_emitted.insert(root_id.clone(), now);
                Some(IndexRefreshRequest {
                    root_id,
                    scope: if burst.full_rescan || burst.projects.is_empty() {
                        RefreshScope::FullRoot
                    } else {
                        RefreshScope::Projects(burst.projects)
                    },
                    reasons: burst.reasons,
                    read_only: true,
                })
            })
            .collect()
    }

    fn add_full_rescan(&mut self, root_id: &str, now: Instant, reason: RefreshReason) {
        let burst = self
            .bursts
            .entry(root_id.to_owned())
            .or_insert_with(|| RootBurst {
                first: now,
                last: now,
                events: 0,
                full_rescan: true,
                projects: BTreeSet::new(),
                reasons: BTreeSet::new(),
            });
        burst.last = now;
        burst.full_rescan = true;
        burst.reasons.insert(reason);
    }
}

/// Merges requests while a root is locked or the index sink is temporarily
/// unavailable. Full-root refresh always supersedes project refreshes.
pub struct IndexRefreshScheduler {
    sink: Arc<dyn IndexRefreshSink>,
    locks: Arc<dyn WatchResourceLocks>,
    pending: Mutex<HashMap<String, IndexRefreshRequest>>,
}

impl IndexRefreshScheduler {
    pub fn new(sink: Arc<dyn IndexRefreshSink>, locks: Arc<dyn WatchResourceLocks>) -> Self {
        Self {
            sink,
            locks,
            pending: Mutex::new(HashMap::new()),
        }
    }

    pub fn enqueue(&self, request: IndexRefreshRequest) {
        debug_assert!(request.read_only);
        let mut pending = self.pending.lock().expect("watch scheduler mutex poisoned");
        pending
            .entry(request.root_id.clone())
            .and_modify(|current| merge_requests(current, &request))
            .or_insert(request);
    }

    pub fn flush(&self) -> usize {
        let root_ids = self
            .pending
            .lock()
            .expect("watch scheduler mutex poisoned")
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        let mut scheduled = 0;
        for root_id in root_ids {
            let Some(_guard) = self.locks.try_acquire_index(&root_id) else {
                continue;
            };
            let request = self
                .pending
                .lock()
                .expect("watch scheduler mutex poisoned")
                .remove(&root_id);
            if let Some(request) = request {
                if self.sink.schedule_read_only(request.clone()).is_ok() {
                    scheduled += 1;
                } else {
                    self.enqueue(request);
                }
            }
        }
        scheduled
    }

    pub fn pending_roots(&self) -> usize {
        self.pending
            .lock()
            .expect("watch scheduler mutex poisoned")
            .len()
    }
}

/// Stoppable event-loop owned by AppState in the final integration. Dropping it
/// always joins the worker, so watcher processing cannot leak a detached thread.
pub struct WatchRuntime {
    sender: Option<mpsc::Sender<WatchEvent>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl WatchRuntime {
    pub fn start(mut coalescer: WatchCoalescer, scheduler: Arc<IndexRefreshScheduler>) -> Self {
        let (sender, receiver) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let worker = thread::Builder::new()
            .name("vibegui-watch-scheduler".to_owned())
            .spawn(move || {
                while !worker_stop.load(Ordering::Acquire) {
                    match receiver.recv_timeout(Duration::from_millis(50)) {
                        Ok(event) => {
                            let _ = coalescer.ingest(event);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    for request in coalescer.drain_ready(Instant::now()) {
                        scheduler.enqueue(request);
                    }
                    scheduler.flush();
                }
            })
            .expect("failed to start watch scheduler thread");
        Self {
            sender: Some(sender),
            stop,
            worker: Some(worker),
        }
    }

    pub fn sender(&self) -> mpsc::Sender<WatchEvent> {
        self.sender.as_ref().expect("watch runtime stopped").clone()
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for WatchRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}

fn merge_requests(current: &mut IndexRefreshRequest, incoming: &IndexRefreshRequest) {
    current.reasons.extend(incoming.reasons.iter().copied());
    current.read_only = true;
    match (&mut current.scope, &incoming.scope) {
        (scope @ RefreshScope::Projects(_), RefreshScope::FullRoot) => {
            *scope = RefreshScope::FullRoot;
        }
        (RefreshScope::Projects(current), RefreshScope::Projects(incoming)) => {
            current.extend(incoming.iter().cloned());
        }
        _ => {}
    }
}

fn project_for_event(root: &Path, event_path: &Path) -> Result<Option<PathBuf>, WatchError> {
    let relative = lexical_relative(root, event_path)
        .ok_or_else(|| WatchError::UnsafePath(event_path.to_path_buf()))?;
    reject_link_ancestors(root, relative)?;
    let Some(first) = relative.components().next() else {
        return Ok(None);
    };
    Ok(Some(root.join(first.as_os_str())))
}

fn lexical_relative<'a>(root: &'a Path, path: &'a Path) -> Option<&'a Path> {
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    path.strip_prefix(root).ok()
}

/// Existing symlink/reparse ancestors are rejected. Missing suffixes are valid
/// because delete/rename notifications commonly arrive after removal.
fn reject_link_ancestors(root: &Path, relative: &Path) -> Result<(), WatchError> {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        if matches!(component, Component::CurDir) {
            continue;
        }
        current.push(component.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(metadata) if is_link_like(&metadata) => return Err(WatchError::UnsafePath(current)),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => return Err(WatchError::UnsafePath(current)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::workspace::{WorkspacePlatform, WorkspaceRootType};
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use tempfile::TempDir;

    fn root(temp: &TempDir) -> WorkspaceRoot {
        WorkspaceRoot {
            id: "root-1".to_owned(),
            name: "Root".to_owned(),
            root_type: WorkspaceRootType::Private,
            path: temp.path().to_path_buf(),
            platform: WorkspacePlatform::current(),
            scan_depth: 3,
            follow_symlinks: false,
            exclude_patterns: Vec::new(),
            enabled: true,
            last_scanned_at: None,
        }
    }

    fn settings() -> WatchSettings {
        WatchSettings {
            debounce: Duration::from_millis(10),
            max_delay: Duration::from_millis(50),
            min_refresh_interval: Duration::ZERO,
            max_events_per_batch: 10,
            max_projects_per_refresh: 3,
            ..WatchSettings::default()
        }
    }

    #[test]
    fn coalesces_high_frequency_changes_by_project() {
        let temp = TempDir::new().unwrap();
        fs::create_dir(temp.path().join("project")).unwrap();
        let start = Instant::now();
        let mut coalescer = WatchCoalescer::new(settings(), [root(&temp)]).unwrap();
        for index in 0..8 {
            coalescer
                .ingest(WatchEvent {
                    root_id: "root-1".to_owned(),
                    path: Some(temp.path().join("project").join(format!("file-{index}"))),
                    kind: WatchEventKind::Modify,
                    observed_at: start,
                })
                .unwrap();
        }
        let requests = coalescer.drain_ready(start + Duration::from_millis(11));
        assert_eq!(requests.len(), 1);
        assert!(requests[0].read_only);
        assert!(matches!(&requests[0].scope, RefreshScope::Projects(paths) if paths.len() == 1));
    }

    #[test]
    fn delete_rename_overflow_and_recovery_fall_back_to_full_scan() {
        let temp = TempDir::new().unwrap();
        let start = Instant::now();
        for kind in [
            WatchEventKind::Delete,
            WatchEventKind::Rename,
            WatchEventKind::Overflow,
        ] {
            let mut coalescer = WatchCoalescer::new(settings(), [root(&temp)]).unwrap();
            coalescer
                .ingest(WatchEvent {
                    root_id: "root-1".to_owned(),
                    path: Some(temp.path().join("gone")),
                    kind,
                    observed_at: start,
                })
                .unwrap();
            assert!(matches!(
                coalescer.drain_ready(start + Duration::from_millis(11))[0].scope,
                RefreshScope::FullRoot
            ));
        }

        let mut coalescer = WatchCoalescer::new(settings(), [root(&temp)]).unwrap();
        coalescer
            .ingest(WatchEvent {
                root_id: "root-1".into(),
                path: None,
                kind: WatchEventKind::RootOffline,
                observed_at: start,
            })
            .unwrap();
        coalescer
            .ingest(WatchEvent {
                root_id: "root-1".into(),
                path: None,
                kind: WatchEventKind::RootOnline,
                observed_at: start,
            })
            .unwrap();
        assert!(matches!(
            coalescer.drain_ready(start + Duration::from_millis(11))[0].scope,
            RefreshScope::FullRoot
        ));
    }

    #[test]
    fn suspend_discards_events_and_resume_schedules_one_rescan() {
        let temp = TempDir::new().unwrap();
        let start = Instant::now();
        let mut coalescer = WatchCoalescer::new(settings(), [root(&temp)]).unwrap();
        coalescer.suspend();
        coalescer
            .ingest(WatchEvent {
                root_id: "root-1".into(),
                path: Some(temp.path().join("project/file")),
                kind: WatchEventKind::Modify,
                observed_at: start,
            })
            .unwrap();
        assert!(coalescer
            .drain_ready(start + Duration::from_millis(11))
            .is_empty());
        coalescer.resume(start);
        let requests = coalescer.drain_ready(start + Duration::from_millis(11));
        assert_eq!(requests.len(), 1);
        assert!(matches!(requests[0].scope, RefreshScope::FullRoot));
    }

    #[test]
    fn event_batch_limit_prevents_task_storms() {
        let temp = TempDir::new().unwrap();
        let start = Instant::now();
        let mut config = settings();
        config.max_events_per_batch = 2;
        let mut coalescer = WatchCoalescer::new(config, [root(&temp)]).unwrap();
        for index in 0..20 {
            coalescer
                .ingest(WatchEvent {
                    root_id: "root-1".into(),
                    path: Some(temp.path().join(format!("project-{index}"))),
                    kind: WatchEventKind::Create,
                    observed_at: start,
                })
                .unwrap();
        }
        let requests = coalescer.drain_ready(start + Duration::from_millis(11));
        assert_eq!(requests.len(), 1);
        assert!(matches!(requests[0].scope, RefreshScope::FullRoot));
        assert!(requests[0]
            .reasons
            .contains(&RefreshReason::BatchLimitExceeded));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_loops_and_paths_outside_root() {
        use std::os::unix::fs::symlink;
        let temp = TempDir::new().unwrap();
        symlink(temp.path(), temp.path().join("loop")).unwrap();
        let mut coalescer = WatchCoalescer::new(settings(), [root(&temp)]).unwrap();
        let now = Instant::now();
        assert!(matches!(
            coalescer.ingest(WatchEvent {
                root_id: "root-1".into(),
                path: Some(temp.path().join("loop/file")),
                kind: WatchEventKind::Modify,
                observed_at: now
            }),
            Err(WatchError::UnsafePath(_))
        ));
        assert!(matches!(
            coalescer.ingest(WatchEvent {
                root_id: "root-1".into(),
                path: Some(temp.path().parent().unwrap().join("outside")),
                kind: WatchEventKind::Modify,
                observed_at: now
            }),
            Err(WatchError::UnsafePath(_))
        ));
    }

    #[derive(Default)]
    struct Sink {
        requests: Mutex<Vec<IndexRefreshRequest>>,
    }
    impl IndexRefreshSink for Sink {
        fn schedule_read_only(&self, request: IndexRefreshRequest) -> Result<(), String> {
            assert!(request.read_only);
            self.requests.lock().unwrap().push(request);
            Ok(())
        }
    }

    struct Locks(AtomicBool);
    impl WatchResourceLocks for Locks {
        fn try_acquire_index(&self, _root_id: &str) -> Option<Box<dyn WatchResourceGuard>> {
            self.0
                .load(Ordering::Acquire)
                .then(|| Box::new(()) as Box<dyn WatchResourceGuard>)
        }
    }

    #[test]
    fn scheduler_merges_while_resource_is_busy() {
        let sink = Arc::new(Sink::default());
        let locks = Arc::new(Locks(AtomicBool::new(false)));
        let scheduler = IndexRefreshScheduler::new(sink.clone(), locks.clone());
        for project in ["a", "b"] {
            scheduler.enqueue(IndexRefreshRequest {
                root_id: "root-1".into(),
                scope: RefreshScope::Projects(BTreeSet::from([PathBuf::from(project)])),
                reasons: BTreeSet::from([RefreshReason::FilesChanged]),
                read_only: true,
            });
        }
        assert_eq!(scheduler.flush(), 0);
        assert_eq!(scheduler.pending_roots(), 1);
        locks.0.store(true, Ordering::Release);
        assert_eq!(scheduler.flush(), 1);
        let requests = sink.requests.lock().unwrap();
        assert!(matches!(&requests[0].scope, RefreshScope::Projects(paths) if paths.len() == 2));
    }

    struct CountingSink(AtomicUsize);
    impl IndexRefreshSink for CountingSink {
        fn schedule_read_only(&self, request: IndexRefreshRequest) -> Result<(), String> {
            assert!(request.read_only);
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    #[test]
    fn runtime_stops_and_joins_its_worker() {
        let temp = TempDir::new().unwrap();
        let coalescer = WatchCoalescer::new(settings(), [root(&temp)]).unwrap();
        let sink = Arc::new(CountingSink(AtomicUsize::new(0)));
        let scheduler = Arc::new(IndexRefreshScheduler::new(
            sink,
            Arc::new(UnlockedWatchResources),
        ));
        let mut runtime = WatchRuntime::start(coalescer, scheduler);
        runtime.stop();
        assert!(runtime.worker.is_none());
    }
}
