use crate::error::ApiError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, Weak};

/// Frozen event names for long-running task streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEventType {
    Started,
    Progress,
    Warning,
    Log,
    WaitingConfirmation,
    Completed,
    Failed,
    Cancelled,
}

impl TaskEventType {
    fn is_lossy(self) -> bool {
        matches!(self, Self::Progress | Self::Log)
    }
}

/// Common event envelope. Timestamps are UTC RFC 3339 strings at the boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskEvent {
    pub task_id: String,
    pub request_id: String,
    pub timestamp: String,
    #[serde(rename = "type")]
    pub event_type: TaskEventType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
    /// Forward-compatible structured metadata. Sensitive values must be
    /// redacted before constructing an event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload: Option<BTreeMap<String, Value>>,
}

impl TaskEvent {
    pub fn new(
        task_id: impl Into<String>,
        request_id: impl Into<String>,
        timestamp: impl Into<String>,
        event_type: TaskEventType,
    ) -> Self {
        Self {
            task_id: task_id.into(),
            request_id: request_id.into(),
            timestamp: timestamp.into(),
            event_type,
            progress: None,
            message: None,
            warning_code: None,
            error: None,
            payload: None,
        }
    }
}

/// In-process bounded fan-out bus.
///
/// Progress events for the same task are coalesced. When a queue is full,
/// progress/log events may be evicted. Warning and terminal events are never
/// discarded: publishers apply backpressure until the consumer receives an
/// event or disconnects. Task execution must not depend on having subscribers.
#[derive(Clone)]
pub struct EventBus {
    inner: Arc<BusInner>,
}

struct BusInner {
    default_capacity: usize,
    subscribers: Mutex<Vec<Weak<SubscriberState>>>,
}

struct SubscriberState {
    capacity: usize,
    queue: Mutex<QueueState>,
    available: Condvar,
    space: Condvar,
}

struct QueueState {
    events: VecDeque<TaskEvent>,
    closed: bool,
}

pub struct EventReceiver {
    state: Arc<SubscriberState>,
}

impl EventBus {
    pub fn new(default_capacity: usize) -> Self {
        assert!(
            default_capacity > 0,
            "event queue capacity must be non-zero"
        );
        Self {
            inner: Arc::new(BusInner {
                default_capacity,
                subscribers: Mutex::new(Vec::new()),
            }),
        }
    }

    pub fn subscribe(&self) -> EventReceiver {
        self.subscribe_with_capacity(self.inner.default_capacity)
    }

    pub fn subscribe_with_capacity(&self, capacity: usize) -> EventReceiver {
        assert!(capacity > 0, "event queue capacity must be non-zero");
        let state = Arc::new(SubscriberState {
            capacity,
            queue: Mutex::new(QueueState {
                events: VecDeque::with_capacity(capacity),
                closed: false,
            }),
            available: Condvar::new(),
            space: Condvar::new(),
        });
        self.inner
            .subscribers
            .lock()
            .expect("event subscriber mutex poisoned")
            .push(Arc::downgrade(&state));
        EventReceiver { state }
    }

    pub fn publish(&self, event: TaskEvent) {
        let subscribers = {
            let mut entries = self
                .inner
                .subscribers
                .lock()
                .expect("event subscriber mutex poisoned");
            let active = entries.iter().filter_map(Weak::upgrade).collect::<Vec<_>>();
            entries.retain(|entry| entry.strong_count() > 0);
            active
        };

        for subscriber in subscribers {
            subscriber.push(event.clone());
        }
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(128)
    }
}

impl SubscriberState {
    fn push(&self, event: TaskEvent) {
        let mut queue = self.queue.lock().expect("event queue mutex poisoned");
        if queue.closed {
            return;
        }

        if event.event_type == TaskEventType::Progress {
            if let Some(existing) = queue.events.iter_mut().rev().find(|queued| {
                queued.event_type == TaskEventType::Progress && queued.task_id == event.task_id
            }) {
                *existing = event;
                self.available.notify_one();
                return;
            }
        }

        if queue.events.len() == self.capacity {
            if event.event_type.is_lossy() {
                return;
            }
            if let Some(index) = queue
                .events
                .iter()
                .position(|queued| queued.event_type.is_lossy())
            {
                queue.events.remove(index);
            }
        }

        while queue.events.len() == self.capacity && !queue.closed {
            queue = self.space.wait(queue).expect("event queue mutex poisoned");
        }
        if !queue.closed {
            queue.events.push_back(event);
            self.available.notify_one();
        }
    }
}

impl EventReceiver {
    pub fn recv(&self) -> Option<TaskEvent> {
        let mut queue = self.state.queue.lock().expect("event queue mutex poisoned");
        while queue.events.is_empty() && !queue.closed {
            queue = self
                .state
                .available
                .wait(queue)
                .expect("event queue mutex poisoned");
        }
        let event = queue.events.pop_front();
        if event.is_some() {
            self.state.space.notify_all();
        }
        event
    }

    pub fn try_recv(&self) -> Option<TaskEvent> {
        let mut queue = self.state.queue.lock().expect("event queue mutex poisoned");
        let event = queue.events.pop_front();
        if event.is_some() {
            self.state.space.notify_all();
        }
        event
    }

    pub fn pending_len(&self) -> usize {
        self.state
            .queue
            .lock()
            .expect("event queue mutex poisoned")
            .events
            .len()
    }
}

impl Drop for EventReceiver {
    fn drop(&mut self) {
        let mut queue = self.state.queue.lock().expect("event queue mutex poisoned");
        queue.closed = true;
        queue.events.clear();
        self.state.space.notify_all();
        self.state.available.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ContractFixture {
        error_codes: Vec<String>,
        task_event_types: Vec<String>,
    }

    fn event(kind: TaskEventType, progress: Option<u8>) -> TaskEvent {
        let mut value = TaskEvent::new("task", "request", "2026-08-15T00:00:00.000Z", kind);
        value.progress = progress;
        value
    }

    #[test]
    fn coalesces_progress_for_a_slow_consumer() {
        let bus = EventBus::new(4);
        let receiver = bus.subscribe();
        for progress in 0..=100 {
            bus.publish(event(TaskEventType::Progress, Some(progress)));
        }
        assert_eq!(receiver.pending_len(), 1);
        assert_eq!(receiver.recv().unwrap().progress, Some(100));
    }

    #[test]
    fn critical_events_evict_lossy_events_but_are_not_lost() {
        let bus = EventBus::new(3);
        let receiver = bus.subscribe();
        bus.publish(event(TaskEventType::Log, None));
        bus.publish(event(TaskEventType::Progress, Some(10)));
        bus.publish(event(TaskEventType::Warning, None));
        bus.publish(event(TaskEventType::Failed, None));

        let events = std::iter::from_fn(|| receiver.try_recv()).collect::<Vec<_>>();
        assert!(events
            .iter()
            .any(|value| value.event_type == TaskEventType::Warning));
        assert!(events
            .iter()
            .any(|value| value.event_type == TaskEventType::Failed));
        assert!(events.len() <= 3);
    }

    #[test]
    fn critical_events_apply_backpressure_instead_of_dropping() {
        let bus = EventBus::new(1);
        let receiver = bus.subscribe();
        bus.publish(event(TaskEventType::Warning, None));
        let publisher = std::thread::spawn(move || {
            bus.publish(event(TaskEventType::Failed, None));
        });

        assert_eq!(receiver.recv().unwrap().event_type, TaskEventType::Warning);
        publisher.join().unwrap();
        assert_eq!(receiver.recv().unwrap().event_type, TaskEventType::Failed);
    }

    #[test]
    fn rust_contract_matches_shared_fixture() {
        let fixture: ContractFixture = serde_json::from_str(include_str!(
            "../../tests/fixtures/protocol/contract-v1.json"
        ))
        .expect("contract fixture should be valid JSON");

        let error_codes = [
            ErrorCode::InvalidArgument,
            ErrorCode::NotFound,
            ErrorCode::PathInvalid,
            ErrorCode::Conflict,
            ErrorCode::NetworkError,
            ErrorCode::DependencyMissing,
            ErrorCode::ProtocolMismatch,
            ErrorCode::MalformedOutput,
            ErrorCode::OutputLimitExceeded,
            ErrorCode::AuthRequired,
            ErrorCode::KeyringUnavailable,
            ErrorCode::SecurityBlocked,
            ErrorCode::ProcessTimeout,
            ErrorCode::ProcessCancelled,
            ErrorCode::IoError,
            ErrorCode::DatabaseError,
            ErrorCode::InternalError,
        ]
        .into_iter()
        .map(|value| {
            serde_json::to_value(value)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect::<Vec<_>>();

        let event_types = [
            TaskEventType::Started,
            TaskEventType::Progress,
            TaskEventType::Warning,
            TaskEventType::Log,
            TaskEventType::WaitingConfirmation,
            TaskEventType::Completed,
            TaskEventType::Failed,
            TaskEventType::Cancelled,
        ]
        .into_iter()
        .map(|value| {
            serde_json::to_value(value)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect::<Vec<_>>();

        assert_eq!(error_codes, fixture.error_codes);
        assert_eq!(event_types, fixture.task_event_types);
    }
}
