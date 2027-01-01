use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! identity {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(formatter)
            }
        }

        impl std::str::FromStr for $name {
            type Err = uuid::Error;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(value).map(Self)
            }
        }
    };
}

identity!(CredentialId);
impl CredentialId {
    /// Reserved for a reference whose local authority was removed on export.
    pub const UNAVAILABLE: Self = Self(Uuid::nil());
}
identity!(TlsProfileId);
identity!(RequestId);
identity!(CaptureId);
identity!(RunProfileId);
identity!(ServiceProfileId);
identity!(StepId);
identity!(WorkspaceId);
identity!(DraftId);
identity!(CollectionId);
identity!(EnvironmentId);
identity!(EnvironmentEntryId);
identity!(CommandId);
identity!(ExecutionId);
identity!(SessionId);
identity!(MigrationId);
identity!(StorageReservationId);
