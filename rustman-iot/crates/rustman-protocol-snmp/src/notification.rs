//! Bounded v2c trap/inform integration through the unchanged upstream public APIs.
mod receiver;
use async_snmp::{Auth, Client, DecodeConfig, Oid, Retry, UdpControl, UdpTransport, VarBind};
pub use receiver::SnmpNotificationReceiver;
use rustman_iot_api::snmp::notification::{
    SnmpNotificationKind, SnmpNotificationSend, SnmpSendOutcome,
};
use std::time::Duration;
use tokio::time::timeout;

struct TransportOwner(Option<UdpControl>);
impl Drop for TransportOwner {
    fn drop(&mut self) {
        if let Some(control) = self.0.take() {
            tokio::spawn(async move {
                control.shutdown().await;
            });
        }
    }
}

/// Sends exactly once. Trap success is local datagram submission, not delivery.
/// Inform success is an observed receiver acknowledgement, not durable processing.
///
/// # Errors
/// Validation fails before transport creation. Later timeout/cancellation is ambiguous
/// delivery and never triggers replay; owner cleanup retires the socket.
pub async fn send(config: &SnmpNotificationSend) -> Result<SnmpSendOutcome, String> {
    config.validate()?;
    let oid: Oid = config
        .trap_oid
        .parse()
        .map_err(|_| "Invalid notification OID")?;
    let bindings = config
        .bindings
        .iter()
        .map(|binding| {
            let oid: Oid = binding.oid.parse().map_err(|_| "Invalid binding OID")?;
            if oid == async_snmp::notification::oids::sys_uptime()
                || oid == async_snmp::notification::oids::snmp_trap_oid()
            {
                return Err(
                    "Mandatory uptime and trap OID bindings are supplied by the upstream sender"
                        .into(),
                );
            }
            Ok(VarBind::new(
                oid,
                super::service::wire_value(&binding.value)?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let duration = Duration::from_millis(config.target.timeout_ms);
    let mut owner = TransportOwner(None);
    let result = timeout(duration, async {
        let address = tokio::net::lookup_host((config.target.host.as_str(), config.target.port))
            .await
            .map_err(|_| "Notification target resolution failed")?
            .next()
            .ok_or("Notification target has no address")?;
        let transport = UdpTransport::builder()
            .bind(if address.is_ipv6() {
                "[::]:0"
            } else {
                "0.0.0.0:0"
            })
            .max_message_size(8192)
            .build()
            .await
            .map_err(|e| safe_error(&e))?;
        owner.0 = Some(transport.control());
        let client = Client::builder(address, Auth::v2c(config.target.community.as_str()))
            .decode_config(DecodeConfig::STRICT)
            .strict_source(true)
            .retry(Retry::none())
            .request_timeout(duration)
            .build_with(&transport)
            .await
            .map_err(|e| safe_error(&e))?;
        match config.kind {
            SnmpNotificationKind::Trap => {
                client
                    .send_trap(&oid, config.uptime_ticks, bindings)
                    .await
                    .map_err(|e| safe_error(&e))?;
                Ok(SnmpSendOutcome::DatagramSent)
            }
            SnmpNotificationKind::Inform => {
                client
                    .send_inform(&oid, config.uptime_ticks, bindings)
                    .await
                    .map_err(|e| safe_error(&e))?;
                Ok(SnmpSendOutcome::ReceiverAcknowledged)
            }
        }
    })
    .await
    .unwrap_or_else(|_| {
        Err("SNMP notification deadline exceeded; delivery is unknown; no replay".into())
    });
    if let Some(control) = owner.0.take() {
        control.shutdown().await;
    }
    result
}

fn safe_error(error: &async_snmp::Error) -> String {
    format!(
        "SNMP notification {} failure; delivery is not confirmed; no replay",
        error.kind().as_str()
    )
}
