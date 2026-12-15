use std::collections::{HashMap, VecDeque};
use std::num::NonZeroUsize;

use rustman_domain::{CommandId, ExecutionId, RequestId, Revision};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionOutcome {
    Completed,
    Failed,
    TimedOut,
    Cancelled,
    Interrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionState {
    Running,
    Cancelling,
    Finished(ExecutionOutcome),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecutionRecord {
    pub id: ExecutionId,
    pub command_id: CommandId,
    pub request_id: RequestId,
    pub revision: Revision,
    pub state: ExecutionState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Started(ExecutionRecord),
    Existing(ExecutionRecord),
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum AdmissionError {
    #[error("Too many active requests; cancel or finish a request before sending another")]
    Capacity,
    #[error("This request already has an active execution")]
    RequestBusy,
    #[error("A command ID cannot be reused for a different request revision")]
    CommandConflict,
}

/// Single-owner admission and lifecycle policy; never holds sockets, tasks, or GUI objects.
/// Recent command deduplication is bounded and does not promise remote exactly-once delivery.
pub struct ExecutionRegistry {
    active: HashMap<ExecutionId, ExecutionRecord>,
    recent: VecDeque<ExecutionRecord>,
    max_active: NonZeroUsize,
    max_recent: NonZeroUsize,
}

impl Default for ExecutionRegistry {
    fn default() -> Self {
        Self::new(
            NonZeroUsize::new(32).unwrap(),
            NonZeroUsize::new(128).unwrap(),
        )
    }
}

impl ExecutionRegistry {
    pub fn new(max_active: NonZeroUsize, max_recent: NonZeroUsize) -> Self {
        Self {
            active: HashMap::new(),
            recent: VecDeque::new(),
            max_active,
            max_recent,
        }
    }

    pub fn admit(
        &mut self,
        command_id: CommandId,
        request_id: RequestId,
        revision: Revision,
    ) -> Result<Admission, AdmissionError> {
        if let Some(record) = self
            .active
            .values()
            .chain(self.recent.iter())
            .find(|record| record.command_id == command_id)
        {
            return if record.request_id == request_id && record.revision == revision {
                Ok(Admission::Existing(*record))
            } else {
                Err(AdmissionError::CommandConflict)
            };
        }
        if self
            .active
            .values()
            .any(|record| record.request_id == request_id)
        {
            return Err(AdmissionError::RequestBusy);
        }
        if self.active.len() >= self.max_active.get() {
            return Err(AdmissionError::Capacity);
        }
        let record = ExecutionRecord {
            id: ExecutionId::new(),
            command_id,
            request_id,
            revision,
            state: ExecutionState::Running,
        };
        self.active.insert(record.id, record);
        Ok(Admission::Started(record))
    }

    pub fn request_cancel(&mut self, id: ExecutionId) -> bool {
        let Some(record) = self.active.get_mut(&id) else {
            return false;
        };
        if record.state != ExecutionState::Running {
            return false;
        }
        record.state = ExecutionState::Cancelling;
        true
    }

    /// Returns a record only for the first terminal transition of an active execution.
    pub fn finish(
        &mut self,
        id: ExecutionId,
        outcome: ExecutionOutcome,
    ) -> Option<ExecutionRecord> {
        let mut record = self.active.remove(&id)?;
        record.state = ExecutionState::Finished(outcome);
        if self.recent.len() == self.max_recent.get() {
            self.recent.pop_front();
        }
        self.recent.push_back(record);
        Some(record)
    }

    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    pub fn active_for_request(&self, request_id: RequestId) -> Option<ExecutionRecord> {
        self.active
            .values()
            .find(|record| record.request_id == request_id)
            .copied()
    }

    pub fn snapshot(&self, id: ExecutionId) -> Option<ExecutionRecord> {
        self.active
            .get(&id)
            .or_else(|| self.recent.iter().find(|record| record.id == id))
            .copied()
    }

    pub fn interrupt_all(&mut self) {
        let ids = self.active.keys().copied().collect::<Vec<_>>();
        for id in ids {
            self.finish(id, ExecutionOutcome::Interrupted);
        }
    }
}
