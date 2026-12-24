//! Debounced filesystem event coalescing (parity §4.3). Pure data structure, unit-testable.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::watch::RawWatchEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingOp {
    Upsert,
    Remove,
}

#[derive(Debug, Clone, Default)]
pub struct Flush {
    /// Coalesced operations keyed by path (upsert/remove).
    pub ops: Vec<(PathBuf, PendingOp)>,
    /// Request a full reconcile of the root (buffer overflow / debounce cap hit).
    pub reconcile_all: bool,
}

impl Flush {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty() && !self.reconcile_all
    }
}

pub struct Debouncer {
    pending: BTreeMap<PathBuf, PendingOp>,
    debounce: Duration,
    last_event: Option<Instant>,
    first_event: Option<Instant>,
    max_entries: usize,
    overflow: bool,
    events_seen: u64,
}

impl Debouncer {
    pub fn new(debounce_ms: u64, max_entries: usize) -> Self {
        Self {
            pending: BTreeMap::new(),
            debounce: Duration::from_millis(debounce_ms.max(10)),
            last_event: None,
            first_event: None,
            max_entries: max_entries.max(16),
            overflow: false,
            events_seen: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty() && !self.overflow
    }

    pub fn events_seen(&self) -> u64 {
        self.events_seen
    }

    /// Push one raw watcher event. Returns `Some(Flush)` when an immediate flush is required
    /// (overflow or entry cap); otherwise the caller flushes on [`Self::poll_due`].
    pub fn push(&mut self, event: RawWatchEvent, now: Instant) -> Option<Flush> {
        self.events_seen += 1;
        match event {
            RawWatchEvent::Overflow => {
                self.overflow = true;
                return Some(self.flush_now());
            }
            RawWatchEvent::Error(_) => {
                self.overflow = true;
                return Some(self.flush_now());
            }
            RawWatchEvent::Upsert(path) => {
                self.touch(now);
                self.pending.insert(path, PendingOp::Upsert);
            }
            RawWatchEvent::Remove(path) => {
                self.touch(now);
                self.pending.insert(path, PendingOp::Remove);
            }
            RawWatchEvent::Rename { from, to } => {
                self.touch(now);
                self.pending.insert(from, PendingOp::Remove);
                self.pending.insert(to, PendingOp::Upsert);
            }
        }
        if self.pending.len() >= self.max_entries {
            self.overflow = true;
            return Some(self.flush_now());
        }
        None
    }

    fn touch(&mut self, now: Instant) {
        if self.first_event.is_none() {
            self.first_event = Some(now);
        }
        self.last_event = Some(now);
    }

    /// Returns a flush when the debounce window has elapsed (or the max delay cap was hit).
    pub fn poll_due(&mut self, now: Instant) -> Option<Flush> {
        if self.pending.is_empty() && !self.overflow {
            self.last_event = None;
            self.first_event = None;
            return None;
        }
        let due_idle = self
            .last_event
            .is_some_and(|last| now.saturating_duration_since(last) >= self.debounce);
        let due_max = self
            .first_event
            .is_some_and(|first| now.saturating_duration_since(first) >= self.debounce * 4);
        if due_idle || due_max || self.pending.len() >= self.max_entries {
            Some(self.flush_now())
        } else {
            None
        }
    }

    pub fn flush_now(&mut self) -> Flush {
        let ops: Vec<(PathBuf, PendingOp)> = std::mem::take(&mut self.pending)
            .into_iter()
            .collect();
        let reconcile_all = std::mem::take(&mut self.overflow);
        self.last_event = None;
        self.first_event = None;
        Flush { ops, reconcile_all }
    }

    /// Discard pending operations and request a reconcile (used when resuming from pause).
    pub fn reset_with_reconcile(&mut self) -> Flush {
        self.pending.clear();
        self.overflow = true;
        self.last_event = None;
        self.first_event = None;
        Flush { ops: Vec::new(), reconcile_all: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_repeated_events_per_path_and_debounces() {
        let mut d = Debouncer::new(300, 1000);
        let t0 = Instant::now();
        let p = PathBuf::from(r"C:\Docs\a.txt");
        assert!(d.push(RawWatchEvent::Upsert(p.clone()), t0).is_none());
        assert!(d.push(RawWatchEvent::Upsert(p.clone()), t0).is_none());
        assert_eq!(d.len(), 1);
        assert!(d.poll_due(t0 + Duration::from_millis(100)).is_none());
        let flush = d.poll_due(t0 + Duration::from_millis(350)).unwrap();
        assert_eq!(flush.ops, vec![(p.clone(), PendingOp::Upsert)]);
        assert!(!flush.reconcile_all);
        assert!(d.is_empty());
    }

    #[test]
    fn later_remove_replaces_upsert_and_vice_versa() {
        let mut d = Debouncer::new(100, 1000);
        let t = Instant::now();
        let p = PathBuf::from(r"C:\Docs\tmp.txt");
        d.push(RawWatchEvent::Upsert(p.clone()), t);
        d.push(RawWatchEvent::Remove(p.clone()), t);
        let flush = d.flush_now();
        assert_eq!(flush.ops, vec![(p.clone(), PendingOp::Remove)]);
        d.push(RawWatchEvent::Remove(p.clone()), t);
        d.push(RawWatchEvent::Upsert(p.clone()), t);
        let flush = d.flush_now();
        assert_eq!(flush.ops, vec![(p, PendingOp::Upsert)]);
    }

    #[test]
    fn rename_becomes_remove_plus_upsert() {
        let mut d = Debouncer::new(100, 1000);
        let t = Instant::now();
        d.push(
            RawWatchEvent::Rename {
                from: PathBuf::from(r"C:\Docs\old.txt"),
                to: PathBuf::from(r"C:\Docs\new.txt"),
            },
            t,
        );
        let flush = d.flush_now();
        assert!(flush.ops.contains(&(PathBuf::from(r"C:\Docs\old.txt"), PendingOp::Remove)));
        assert!(flush.ops.contains(&(PathBuf::from(r"C:\Docs\new.txt"), PendingOp::Upsert)));
    }

    #[test]
    fn overflow_requests_reconcile_and_cap_forces_flush() {
        let mut d = Debouncer::new(100, 16);
        let t = Instant::now();
        let flush = d.push(RawWatchEvent::Overflow, t).unwrap();
        assert!(flush.reconcile_all);
        for i in 0..20 {
            let res = d.push(RawWatchEvent::Upsert(PathBuf::from(format!(r"C:\f{i}.txt"))), t);
            if i < 15 {
                assert!(res.is_none());
            } else {
                assert!(res.unwrap().reconcile_all);
                break;
            }
        }
    }

    #[test]
    fn max_delay_forces_flush_under_continuous_events() {
        let mut d = Debouncer::new(100, 1000);
        let t0 = Instant::now();
        for i in 0..10 {
            d.push(RawWatchEvent::Upsert(PathBuf::from(format!(r"C:\f{i}.txt"))), t0 + Duration::from_millis(i * 60));
        }
        // First event was 540ms ago; max delay = 400ms -> due.
        let flush = d.poll_due(t0 + Duration::from_millis(600)).unwrap();
        assert_eq!(flush.ops.len(), 10);
    }
}
