//! Read-only SNMP v2c UDP integration through unchanged public upstream APIs.
mod values;
mod connector;
pub mod service;
pub mod notification;
pub use connector::SnmpConnector;
use async_snmp::{
    Auth, Client, DecodeConfig, Oid, ResponseShapePolicy, Retry, UdpControl, UdpHandle,
    UdpTransport,
};
use rustman_iot_api::snmp::{
    SnmpCommand, SnmpCompletion, SnmpConnection, SnmpReply, MAX_OIDS, MAX_REPLY_BYTES,
};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

pub struct SnmpSession {
    client: Option<Client<UdpHandle>>,
    control: Option<UdpControl>,
    timeout: Duration,
}

impl SnmpSession {
    /// Prepares a v2c UDP endpoint; this does not establish agent reachability.
    ///
    /// # Errors
    /// Returns bounded, credential-free configuration, resolution or bind failures.
    pub async fn connect(config: &SnmpConnection) -> Result<Self, String> {
        config.validate()?;
        let duration = Duration::from_millis(config.timeout_ms);
        let deadline = Instant::now() + duration;
        timeout_at(deadline, async {
            let address = tokio::net::lookup_host((config.host.as_str(), config.port))
                .await
                .map_err(|_| "SNMP host resolution failed")?
                .next()
                .ok_or("SNMP host has no address")?;
            let bind = if address.is_ipv6() {
                "[::]:0"
            } else {
                "0.0.0.0:0"
            };
            let transport = UdpTransport::builder()
                .bind(bind)
                .max_message_size(65_507)
                .build()
                .await
                .map_err(|error| safe_error(&error))?;
            let control = transport.control();
            let client = Client::builder(address, Auth::v2c(config.community.as_str()))
                .strict_source(true)
                .decode_config(DecodeConfig::STRICT)
                .response_shape_policy(ResponseShapePolicy::Strict)
                .max_oids_per_request(MAX_OIDS)
                .retry(Retry::none())
                .request_timeout(duration)
                .build_with(&transport)
                .await
                .map_err(|error| safe_error(&error))?;
            Ok(Self {
                client: Some(client),
                control: Some(control),
                timeout: duration,
            })
        })
        .await
        .map_err(|_| "SNMP endpoint preparation timed out")?
    }

    /// Executes one bounded, explicitly requested read. Nothing retries on timeout.
    ///
    /// # Errors
    /// Returns safe validation/transport errors. Incomplete walks preserve observed rows.
    pub async fn execute(&mut self, command: &SnmpCommand) -> Result<SnmpReply, String> {
        command.validate()?;
        let client = self
            .client
            .as_ref()
            .ok_or("SNMP endpoint closed; prepare it again explicitly")?;
        let deadline = Instant::now() + self.timeout;
        if let SnmpCommand::Walk { root, rows, pages } = command {
            return walk(client, parse_oid(root)?, *rows, *pages, deadline).await;
        }
        let text = match command {
            SnmpCommand::Get { oids }
            | SnmpCommand::GetNext { oids }
            | SnmpCommand::GetBulk { oids, .. } => oids,
            SnmpCommand::Walk { .. } => unreachable!(),
        };
        let oids = text
            .iter()
            .map(|oid| parse_oid(oid))
            .collect::<Result<Vec<_>, _>>()?;
        let bindings = timeout_at(deadline, async {
            match command {
                SnmpCommand::Get { .. } => client.get_many(&oids).await.map(|reply| reply.varbinds),
                SnmpCommand::GetNext { .. } => client
                    .get_next_many(&oids)
                    .await
                    .map(|reply| reply.varbinds),
                SnmpCommand::GetBulk { repetitions, .. } => {
                    client.get_bulk(&oids, 0, u32::from(*repetitions)).await
                }
                SnmpCommand::Walk { .. } => unreachable!(),
            }
        })
        .await
        .map_err(|_| "SNMP read timed out; no timeout retry was sent")?
        .map_err(|error| safe_error(&error))?;
        let received_ms = values::receipt_ms()?;
        let mut reply = empty_reply();
        reply.pages = 1;
        let maximum = match command {
            SnmpCommand::GetBulk { repetitions, .. } => oids.len() * usize::from(*repetitions),
            _ => oids.len(),
        };
        if bindings.len() > maximum {
            return Err("SNMP response exceeded the requested binding count".into());
        }
        let mut remaining = MAX_REPLY_BYTES - 1024;
        for binding in bindings {
            if !append(&mut reply, binding, received_ms, &mut remaining)? {
                reply.completion = SnmpCompletion::ByteLimit;
                reply.message =
                    "Response exceeded the display byte budget; retained rows are incomplete"
                        .into();
                break;
            }
        }
        Ok(reply)
    }

    /// Retires the owned socket and wakes pending operations without replay.
    pub async fn disconnect(&mut self) {
        self.client = None;
        if let Some(control) = self.control.take() {
            control.shutdown().await;
        }
    }
}

fn parse_oid(text: &str) -> Result<Oid, String> {
    text.parse().map_err(|_| "Invalid numeric OID".into())
}

fn safe_error(error: &async_snmp::Error) -> String {
    // Upstream detailed errors can include complete bindings. Keep credentials/data out of diagnostics.
    if let async_snmp::Error::Snmp { status, index, .. } = error {
        return format!("SNMP agent rejected the read: {status} at binding {index}");
    }
    format!(
        "SNMP {} failure; no timeout retry was sent",
        error.kind().as_str()
    )
}

fn empty_reply() -> SnmpReply {
    SnmpReply {
        bindings: Vec::new(),
        completion: SnmpCompletion::Complete,
        pages: 0,
        message: "Observed response; v2c community and payload are plaintext".into(),
    }
}

fn append(
    reply: &mut SnmpReply,
    binding: async_snmp::VarBind,
    received_ms: u64,
    remaining: &mut usize,
) -> Result<bool, String> {
    let value = values::binding(binding, received_ms)?;
    let size = serde_json::to_vec(&value)
        .map_err(|_| "SNMP observation serialization failed")?
        .len()
        + 1;
    if size > *remaining {
        return Ok(false);
    }
    *remaining -= size;
    reply.bindings.push(value);
    Ok(true)
}

async fn walk(
    client: &Client<UdpHandle>,
    root: Oid,
    rows: u16,
    pages: u16,
    deadline: Instant,
) -> Result<SnmpReply, String> {
    let mut reply = empty_reply();
    let mut cursor = root.clone();
    let mut remaining = MAX_REPLY_BYTES - 1024;
    for _ in 0..pages {
        let result = timeout_at(
            deadline,
            client.get_bulk(std::slice::from_ref(&cursor), 0, 16),
        )
        .await;
        let bindings = match result {
            Ok(Ok(bindings)) => bindings,
            Ok(Err(error)) => {
                reply.completion = if error.kind() == async_snmp::ErrorKind::Timeout {
                    SnmpCompletion::Timeout
                } else {
                    SnmpCompletion::Rejected
                };
                reply.message = safe_error(&error);
                return Ok(reply);
            }
            Err(_) => {
                reply.completion = SnmpCompletion::Timeout;
                reply.message =
                    "Walk deadline reached; retained observations are incomplete".into();
                return Ok(reply);
            }
        };
        let received_ms = values::receipt_ms()?;
        reply.pages += 1;
        if bindings.is_empty() || bindings.len() > 16 {
            reply.completion = SnmpCompletion::Rejected;
            reply.message = "Agent returned an empty or oversized walk page".into();
            return Ok(reply);
        }
        for binding in bindings {
            if binding.value == async_snmp::Value::EndOfMibView {
                reply.message =
                    "Subtree walk complete; observations are not an atomic snapshot".into();
                return Ok(reply);
            }
            if binding.value.is_exception() || binding.oid <= cursor {
                reply.completion = SnmpCompletion::Rejected;
                reply.message =
                    "Walk stopped at an unexpected exception or non-increasing OID".into();
                return Ok(reply);
            }
            if !binding.oid.starts_with(&root) {
                reply.message =
                    "Subtree walk complete; observations are not an atomic snapshot".into();
                return Ok(reply);
            }
            if reply.bindings.len() == usize::from(rows) {
                reply.completion = SnmpCompletion::RowLimit;
                reply.message = "Walk row limit reached; subtree traversal is incomplete".into();
                return Ok(reply);
            }
            cursor = binding.oid.clone();
            if !append(&mut reply, binding, received_ms, &mut remaining)? {
                reply.completion = SnmpCompletion::ByteLimit;
                reply.message = "Walk byte budget reached; subtree traversal is incomplete".into();
                return Ok(reply);
            }
        }
    }
    reply.completion = SnmpCompletion::PageLimit;
    reply.message = "Walk page limit reached; subtree traversal is incomplete".into();
    Ok(reply)
}
