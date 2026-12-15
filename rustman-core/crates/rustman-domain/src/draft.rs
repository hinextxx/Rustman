use serde::{Deserialize, Serialize};

use crate::RequestId;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Revision(u64);

impl Revision {
    pub const INITIAL: Self = Self(0);

    pub fn value(self) -> u64 {
        self.0
    }

    fn next(self) -> Result<Self, RevisionError> {
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or(RevisionError::Exhausted)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RevisionError {
    #[error("Draft revision conflict: expected {expected:?}, current {current:?}")]
    Conflict {
        expected: Revision,
        current: Revision,
    },
    #[error("Draft revision counter is exhausted")]
    Exhausted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraftSnapshot<T> {
    pub request_id: RequestId,
    pub revision: Revision,
    pub value: T,
}

pub struct Draft<T> {
    snapshot: DraftSnapshot<T>,
}

impl<T: Clone + PartialEq> Draft<T> {
    pub fn from_snapshot(snapshot: DraftSnapshot<T>) -> Self {
        Self { snapshot }
    }

    pub fn new(request_id: RequestId, value: T) -> Self {
        Self {
            snapshot: DraftSnapshot {
                request_id,
                revision: Revision::INITIAL,
                value,
            },
        }
    }

    pub fn revision(&self) -> Revision {
        self.snapshot.revision
    }

    pub fn request_id(&self) -> RequestId {
        self.snapshot.request_id
    }

    pub fn value(&self) -> &T {
        &self.snapshot.value
    }

    pub fn replace(&mut self, expected: Revision, value: T) -> Result<Revision, RevisionError> {
        if expected != self.snapshot.revision {
            return Err(RevisionError::Conflict {
                expected,
                current: self.snapshot.revision,
            });
        }
        if self.snapshot.value != value {
            self.snapshot.revision = expected.next()?;
            self.snapshot.value = value;
        }
        Ok(self.snapshot.revision)
    }

    pub fn capture(&self) -> DraftSnapshot<T> {
        self.snapshot.clone()
    }

    /// Advance the same edit fence when separately owned authoring metadata changes.
    pub fn touch(&mut self, expected: Revision) -> Result<Revision, RevisionError> {
        if expected != self.snapshot.revision {
            return Err(RevisionError::Conflict {
                expected,
                current: self.snapshot.revision,
            });
        }
        self.snapshot.revision = expected.next()?;
        Ok(self.snapshot.revision)
    }
}
