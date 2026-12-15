use crate::SimulatorError;
use serde::{Deserialize, Serialize};

/// Local file references only; private-key bytes never enter service profiles.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpServerTlsFiles {
    pub certificate_file: String,
    pub private_key_file: String,
    pub client_ca_file: Option<String>,
}
impl std::fmt::Debug for HttpServerTlsFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpServerTlsFiles")
            .field("client_auth_required", &self.client_ca_file.is_some())
            .finish_non_exhaustive()
    }
}
impl HttpServerTlsFiles {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        for path in [&self.certificate_file, &self.private_key_file]
            .into_iter()
            .chain(self.client_ca_file.iter())
        {
            if !std::path::Path::new(path).is_absolute()
                || path.len() > 4096
                || path.chars().any(char::is_control)
            {
                return Err(SimulatorError::InvalidConfiguration(
                    "TLS files require absolute paths of at most 4096 bytes".into(),
                ));
            }
        }
        Ok(())
    }
}
