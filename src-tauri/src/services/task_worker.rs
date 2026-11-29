//! Bounded asynchronous task execution with concurrency and resource locks.
//!
//! The worker owns no business logic. Callers submit a future factory and the
//! worker keeps the persisted [`TaskService`] lifecycle in sync with execution.

use crate::error::ErrorCode;
use crate::services::process_runner::CancellationToken;
use crate::services::task::{TaskService, TaskServiceError, TaskStatus};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Mutex as AsyncMutex, Semaphore};
use tokio::task::JoinHandle;

pub type TaskFuture =
    Pin<Box<dyn Future<Output = Result<Option<String>, TaskExecutionError>> + Send>>;
type TaskFactory = Box<dyn FnOnce(Arc<CancellationToken>) -> TaskFuture + Send>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskExecutionError {
    pub code: ErrorCode,
    pub message: String,
}

impl TaskExecutionError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

struct WorkItem {
    task_id: String,
    resource_key: Option<String>,
    timeout: Duration,
    factory: TaskFactory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmitError {
    QueueFull,
    ShuttingDown,
    Task(TaskServiceError),
}

/// Handle to a running dispatcher. Dropping it does not abort submitted work;
/// call [`TaskWorker::shutdown`] during orderly application shutdown.
pub struct TaskWorker {
    sender: Mutex<Option<mpsc::Sender<WorkItem>>>,
    dispatcher: Mutex<Option<JoinHandle<()>>>,
    service: Arc<TaskService>,
}

impl TaskWorker {
    pub fn start(service: Arc<TaskService>, queue_capacity: usize, concurrency: usize) -> Self {
        assert!(queue_capacity > 0, "task queue capacity must be non-zero");
        assert!(concurrency > 0, "task concurrency must be non-zero");

        let (sender, mut receiver) = mpsc::channel::<WorkItem>(queue_capacity);
        let semaphore = Arc::new(Semaphore::new(concurrency));
        let resource_locks = Arc::new(AsyncMutex::new(
            HashMap::<String, Arc<AsyncMutex<()>>>::new(),
        ));
        let dispatcher_service = service.clone();
        let dispatcher = tokio::spawn(async move {
            let mut running = Vec::new();
            loop {
                // Reserve execution capacity before removing an item so the
                // channel's capacity is the actual queued-work bound.
                let permit = match semaphore.clone().acquire_owned().await {
                    Ok(permit) => permit,
                    Err(_) => break,
                };
                let Some(item) = receiver.recv().await else {
                    drop(permit);
                    break;
                };
                let service = dispatcher_service.clone();
                let locks = resource_locks.clone();
                running.push(tokio::spawn(async move {
                    let _permit = permit;
                    execute_item(service, locks, item).await;
                }));
                running.retain(|task| !task.is_finished());
            }
            for task in running {
                let _ = task.await;
            }
        });

        Self {
            sender: Mutex::new(Some(sender)),
            dispatcher: Mutex::new(Some(dispatcher)),
            service,
        }
    }

    /// Enqueues already-persisted task work without waiting for queue space.
    /// A full queue is reported deterministically to keep producers bounded.
    pub fn submit<F, Fut>(
        &self,
        task_id: impl Into<String>,
        resource_key: Option<String>,
        timeout: Duration,
        job: F,
    ) -> Result<(), SubmitError>
    where
        F: FnOnce(Arc<CancellationToken>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<Option<String>, TaskExecutionError>> + Send + 'static,
    {
        let task_id = task_id.into();
        let task = self.service.get(&task_id).map_err(SubmitError::Task)?;
        if task.status != TaskStatus::Queued {
            return Err(SubmitError::Task(TaskServiceError::InvalidTransition {
                from: task.status,
                to: TaskStatus::Running,
            }));
        }
        let item = WorkItem {
            task_id,
            resource_key,
            timeout,
            factory: Box::new(move |token| Box::pin(job(token))),
        };
        let sender = self
            .sender
            .lock()
            .expect("task worker sender mutex poisoned")
            .clone()
            .ok_or(SubmitError::ShuttingDown)?;
        sender.try_send(item).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => SubmitError::QueueFull,
            mpsc::error::TrySendError::Closed(_) => SubmitError::ShuttingDown,
        })
    }

    /// Stops accepting work and waits for queued/running jobs to settle.
    pub async fn shutdown(&self) {
        self.sender
            .lock()
            .expect("task worker sender mutex poisoned")
            .take();
        let dispatcher = self
            .dispatcher
            .lock()
            .expect("task worker dispatcher mutex poisoned")
            .take();
        if let Some(dispatcher) = dispatcher {
            let _ = dispatcher.await;
        }
    }
}

async fn execute_item(
    service: Arc<TaskService>,
    resource_locks: Arc<AsyncMutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
    item: WorkItem,
) {
    let resource_lock = if let Some(key) = &item.resource_key {
        Some({
            let mut locks = resource_locks.lock().await;
            locks
                .entry(key.clone())
                .or_insert_with(|| Arc::new(AsyncMutex::new(())))
                .clone()
        })
    } else {
        None
    };
    let _resource_guard = match &resource_lock {
        Some(lock) => Some(lock.lock().await),
        None => None,
    };

    // A queued task may have been cancelled while waiting for capacity/lock.
    if service.get(&item.task_id).map(|task| task.status) != Ok(TaskStatus::Queued) {
        return;
    }
    if service.start(&item.task_id).is_err() {
        return;
    }
    let token = match service.cancellation_token(&item.task_id) {
        Ok(token) => token,
        Err(_) => return,
    };
    let future = (item.factory)(token.clone());
    match tokio::time::timeout(item.timeout, future).await {
        Ok(Ok(message)) => {
            // Cancellation wins the race against a cooperative job returning.
            if token.is_cancelled() {
                if service.get(&item.task_id).map(|task| task.status) == Ok(TaskStatus::Running) {
                    let _ = service.cancel(&item.task_id);
                }
            } else {
                let _ = service.succeed(&item.task_id, message.as_deref());
            }
        }
        Ok(Err(error)) => {
            if service.get(&item.task_id).map(|task| task.status) == Ok(TaskStatus::Running) {
                let _ = service.fail(&item.task_id, error.code, Some(&error.message));
            }
        }
        Err(_) => {
            token.cancel();
            if service.get(&item.task_id).map(|task| task.status) == Ok(TaskStatus::Running) {
                let _ = service.fail(
                    &item.task_id,
                    ErrorCode::ProcessTimeout,
                    Some("Task execution timed out"),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use crate::services::task::{
        CreateTask, InMemoryTaskRepository, OperationClass, RiskLevel, TaskRecord,
    };
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;

    fn service() -> Arc<TaskService> {
        Arc::new(TaskService::new(
            Arc::new(InMemoryTaskRepository::default()),
            EventBus::new(16),
        ))
    }

    fn create(service: &TaskService, project: &str) -> TaskRecord {
        service
            .create(CreateTask {
                operation_type: "test".to_owned(),
                project_reference: Some(project.to_owned()),
                risk_level: RiskLevel::Medium,
                operation_class: OperationClass::Write,
                actor: "test".to_owned(),
                local_session_id: "session".to_owned(),
                executable: PathBuf::from("fixture"),
                args: vec![OsString::from("run")],
                parent_task_id: None,
                retry_of_task_id: None,
            })
            .unwrap()
    }

    async fn wait_for_status(service: &TaskService, id: &str, status: TaskStatus) {
        for _ in 0..100 {
            if service.get(id).unwrap().status == status {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("task {id} did not reach {status:?}");
    }

    #[tokio::test]
    async fn queue_is_bounded_and_shutdown_drains_work() {
        let service = service();
        let worker = TaskWorker::start(service.clone(), 1, 1);
        let release = Arc::new(Notify::new());
        let first = create(&service, "a");
        let second = create(&service, "b");
        let third = create(&service, "c");
        let first_release = release.clone();
        worker
            .submit(
                &first.id,
                None,
                Duration::from_secs(5),
                move |_| async move {
                    first_release.notified().await;
                    Ok(None)
                },
            )
            .unwrap();
        wait_for_status(&service, &first.id, TaskStatus::Running).await;
        worker
            .submit(&second.id, None, Duration::from_secs(5), |_| async {
                Ok(None)
            })
            .unwrap();
        assert_eq!(
            worker.submit(&third.id, None, Duration::from_secs(5), |_| async {
                Ok(None)
            }),
            Err(SubmitError::QueueFull)
        );
        release.notify_one();
        worker.shutdown().await;
        assert_eq!(
            service.get(&first.id).unwrap().status,
            TaskStatus::Succeeded
        );
        assert_eq!(
            service.get(&second.id).unwrap().status,
            TaskStatus::Succeeded
        );
        assert_eq!(service.get(&third.id).unwrap().status, TaskStatus::Queued);
    }

    #[tokio::test]
    async fn same_resource_never_executes_concurrently() {
        let service = service();
        let worker = TaskWorker::start(service.clone(), 4, 2);
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        for _ in 0..2 {
            let task = create(&service, "same-project");
            let active = active.clone();
            let maximum = maximum.clone();
            worker
                .submit(
                    task.id,
                    Some("project:same-project".to_owned()),
                    Duration::from_secs(2),
                    move |_| async move {
                        let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                        maximum.fetch_max(current, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(30)).await;
                        active.fetch_sub(1, Ordering::SeqCst);
                        Ok(None)
                    },
                )
                .unwrap();
        }
        worker.shutdown().await;
        assert_eq!(maximum.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn timeout_sets_stable_terminal_state() {
        let service = service();
        let worker = TaskWorker::start(service.clone(), 1, 1);
        let task = create(&service, "slow");
        worker
            .submit(&task.id, None, Duration::from_millis(10), |_| async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                Ok(None)
            })
            .unwrap();
        worker.shutdown().await;
        let task = service.get(&task.id).unwrap();
        assert_eq!(task.status, TaskStatus::Failed);
        assert_eq!(task.error_code.as_deref(), Some("PROCESS_TIMEOUT"));
    }
}
