//! Bounded session-only metadata captured from an already prepared attempt.
use crate::{
    domain::{ExecutionId, RequestId},
    preparation::PreparedRequest,
    protocol::*,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpAttemptInspection {
    pub request_id: RequestId,
    pub execution_id: ExecutionId,
    pub transport_admitted: bool,
    metadata: String,
}

impl HttpAttemptInspection {
    pub(super) fn capture(
        request_id: RequestId,
        execution_id: ExecutionId,
        prepared: &PreparedRequest,
    ) -> Option<Self> {
        let (
            ProtocolConfig::Http(config),
            ProtocolOperation::HttpRequest {
                method,
                url,
                headers,
                body,
            },
        ) = (&prepared.config, &prepared.operation)
        else {
            return None;
        };
        let endpoint = url::Url::parse(url).ok()?;
        let origin = endpoint.origin().ascii_serialization();
        let origin = if origin.len() <= 1024 {
            origin
        } else {
            "[origin exceeds display limit]".into()
        };
        let (body_kind, bytes, parts) = match body {
            HttpBodyPayload::Bytes(bytes) => ("Bytes", bytes.len(), 0),
            HttpBodyPayload::Multipart(parts) => (
                "Multipart",
                parts
                    .iter()
                    .fold(0_usize, |total, part| total.saturating_add(part.data.len())),
                parts.len(),
            ),
        };
        let mut names = Vec::new();
        let mut hidden = 0_usize;
        for (name, _) in headers {
            // Custom header names may themselves be templated secrets. Keep only a fixed vocabulary.
            match name.to_ascii_lowercase().as_str() {
                "accept"
                | "content-type"
                | "authorization"
                | "cookie"
                | "user-agent"
                | "accept-encoding"
                | "content-length"
                | "host"
                | "proxy-authorization" => names.push(name.to_ascii_lowercase()),
                _ => hidden += 1,
            }
        }
        names.sort();
        names.dedup();
        let metadata = format!(
            "Method: {}\nOrigin: {origin}\nPath, query names/values, userinfo and fragment: withheld\nQuery pairs: {}\nPrepared headers: {}\nStandard header names: {}\nCustom header names withheld: {hidden}\nAll header values: withheld\nBody: {body_kind}\nPayload bytes: {bytes}\nMultipart parts: {parts}\nBody bytes, part names and filenames: not retained\nDeadline: {} ms\nFollow redirects: {}\nReceive cookie storage: {}\nProxy configured: {}\nTLS profile material present: {}\nTLS validation relaxed: {}\nResponse byte limit: {}",
            format!("{method:?}").to_uppercase(),
            endpoint.query_pairs().count(),
            headers.len(),
            names.join(", "),
            config.timeout_ms,
            config.follow_redirects,
            config.store_received_cookies,
            config.http_proxy.is_some() || config.https_proxy.is_some(),
            config.tls.is_some(),
            config.accept_invalid_certificates || config.accept_invalid_hostnames,
            config.max_response_bytes,
        );
        Some(Self {
            request_id,
            execution_id,
            transport_admitted: false,
            metadata,
        })
    }

    pub fn retained_bytes(&self) -> usize {
        self.metadata.len()
    }

    pub fn text(&self) -> String {
        format!(
            "Request: {}\nAttempt: {}\nTransport queue admitted: {}\n\n{}\n\nCaptured after scripts, templates and security preparation. This is not a wire capture. Queue admission does not prove bytes were sent or received. Redirect hops, adapter-generated headers, multipart boundaries and cookie-jar additions are not recorded.",
            self.request_id, self.execution_id, self.transport_admitted, self.metadata
        )
    }
}
