//! Single-flight, cooperative cancellation for read-only recovery hashing.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

#[derive(Default)]
pub struct RecoveryWorker {
    active: Mutex<Option<(String, Arc<AtomicBool>)>>,
}
pub struct ReviewLease<'a> {
    worker: &'a RecoveryWorker,
    cancelled: Arc<AtomicBool>,
}
impl RecoveryWorker {
    pub fn begin(&self, request_id: &str) -> Option<ReviewLease<'_>> {
        let mut active = self.active.lock().ok()?;
        if active.is_some() {
            return None;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        *active = Some((request_id.to_owned(), cancelled.clone()));
        Some(ReviewLease {
            worker: self,
            cancelled,
        })
    }
    pub fn cancel(&self, request_id: &str) -> bool {
        let Ok(active) = self.active.lock() else {
            return false;
        };
        if let Some((id, cancelled)) = active.as_ref() {
            if id == request_id {
                cancelled.store(true, Ordering::Release);
                return true;
            }
        }
        false
    }
}
impl ReviewLease<'_> {
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}
impl Drop for ReviewLease<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.worker.active.lock() {
            *active = None;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_does_not_release_slot_until_worker_stops() {
        let worker = RecoveryWorker::default();
        let lease = worker.begin("one").unwrap();
        assert!(worker.begin("two").is_none());
        assert!(!worker.cancel("two"));
        assert!(worker.cancel("one"));
        assert!(lease.cancelled());
        assert!(worker.begin("two").is_none());
        drop(lease);
        assert!(!worker.begin("two").unwrap().cancelled());
    }
}
