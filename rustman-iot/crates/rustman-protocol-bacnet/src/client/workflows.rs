use super::{Result, DataValue, BacnetIpClient, RuntimeError, Ipv4Addr, Duration, parse_target, timeout, decode_property_values};
use bacnet_services::{common::PropertyReference, rpm::ReadAccessSpecification};
use rustman_iot_api::bacnet::{BacnetCommand, BacnetDevice, BacnetProperty, BacnetReply};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn received_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

pub(super) fn property(target: String, value: Result<DataValue>) -> BacnetProperty {
    let (value, error) = match value {
        Ok(value) => (Some(value), None),
        Err(error) => (None, Some(error.to_string())),
    };
    BacnetProperty {
        target,
        value,
        error,
        received_ms: received_ms(),
    }
}

impl BacnetIpClient {
    pub(super) async fn workflow(&mut self, command: BacnetCommand) -> Result<BacnetReply> {
        match command {
            BacnetCommand::Discover {
                low,
                high,
                window_ms,
                lan_scope,
            } => self.discover(low, high, window_ms, lan_scope).await,
            BacnetCommand::Browse { device, start } => self.browse(device, start).await,
            BacnetCommand::ReadProperties {
                targets,
                sequential,
            } => self.read_properties(targets, sequential).await,
            BacnetCommand::Subscribe {
                target,
                lifetime,
                renew,
            } => self.subscribe(target, lifetime, renew).await,
            BacnetCommand::Unsubscribe { target } => self.unsubscribe(&target).await,
            BacnetCommand::Notifications => Ok(self.notifications()),
        }
    }

    async fn discover(
        &self,
        low: u32,
        high: u32,
        window_ms: u64,
        lan_scope: bool,
    ) -> Result<BacnetReply> {
        if self.local_interface.is_unspecified() {
            return Err(RuntimeError::Operation(
                "Choose an explicit local IPv4 interface before discovery".into(),
            ));
        }
        let ip = Ipv4Addr::new(
            self.destination_mac[0],
            self.destination_mac[1],
            self.destination_mac[2],
            self.destination_mac[3],
        );
        if (ip.is_broadcast() || ip.octets()[3] == 255) && !lan_scope {
            return Err(RuntimeError::Operation(
                "Broadcast discovery requires explicit LAN scope consent".into(),
            ));
        }
        self.client.clear_devices().await;
        let began = std::time::Instant::now();
        self.client
            .who_is_directed(&self.destination_mac, Some(low), Some(high))
            .await
            .map_err(|e| RuntimeError::Operation(e.to_string()))?;
        tokio::time::sleep(Duration::from_millis(window_ms)).await;
        let mut devices = self
            .client
            .discovered_devices()
            .await
            .into_iter()
            .filter(|d| {
                d.last_seen >= began
                    && d.source_network.is_none()
                    && (low..=high).contains(&d.object_identifier.instance_number())
                    && (lan_scope || d.mac_address.as_ref() == self.destination_mac)
            })
            .filter_map(|d| {
                let mac: &[u8] = &d.mac_address;
                let [ip_a, ip_b, ip_c, ip_d, port_high, port_low] = mac else {
                    return None;
                };
                Some(BacnetDevice {
                    instance: d.object_identifier.instance_number(),
                    host: Ipv4Addr::new(*ip_a, *ip_b, *ip_c, *ip_d).to_string(),
                    port: u16::from_be_bytes([*port_high, *port_low]),
                    vendor: d.vendor_id,
                })
            })
            .take(64)
            .collect::<Vec<_>>();
        devices.sort_by_key(|d| d.instance);
        Ok(BacnetReply {
            message: format!(
                "{} device(s); one explicit Who-Is, {window_ms} ms window, maximum 64 results",
                devices.len()
            ),
            devices,
            ..BacnetReply::default()
        })
    }

    async fn browse(&self, device: u32, start: u32) -> Result<BacnetReply> {
        let total = self
            .read(parse_target(&format!("device:{device}/object-list[0]"))?)
            .await?;
        let DataValue::Unsigned(total) = total else {
            return Err(RuntimeError::Operation(
                "Object-list length is not unsigned".into(),
            ));
        };
        let end = u64::from(start).saturating_add(31).min(total);
        let targets =
            (u64::from(start)..=end).map(|index| format!("device:{device}/object-list[{index}]"));
        // A bounded page of explicit array reads also works without RPM support.
        let mut reply = BacnetReply {
            message: format!("Objects {start}..{end} of {total}; indexed reads"),
            ..BacnetReply::default()
        };
        for target in targets {
            let result = self.read(parse_target(&target)?).await;
            let fatal = matches!(
                result,
                Err(RuntimeError::Timeout | RuntimeError::Connection(_))
            );
            reply.properties.push(property(target, result));
            if fatal {
                reply.message.push_str("; interrupted by transport failure");
                return Ok(reply);
            }
        }
        reply.next_index = if end < total {
            u32::try_from(end + 1).ok()
        } else {
            None
        };
        Ok(reply)
    }

    async fn read_properties(&self, targets: Vec<String>, sequential: bool) -> Result<BacnetReply> {
        // Parse every target before starting any request.
        let parsed = targets
            .iter()
            .map(|t| parse_target(t))
            .collect::<Result<Vec<_>>>()?;
        let mut reply = BacnetReply::default();
        if sequential {
            reply.message = "Explicit sequential ReadProperty; not an atomic snapshot".into();
            let mut interrupted = false;
            for (target, parsed) in targets.into_iter().zip(parsed) {
                let result = if interrupted {
                    Err(RuntimeError::Operation(
                        "Not attempted after transport interruption".into(),
                    ))
                } else {
                    self.read(parsed).await
                };
                interrupted |= matches!(
                    result,
                    Err(RuntimeError::Timeout | RuntimeError::Connection(_))
                );
                reply.properties.push(property(target, result));
            }
            return Ok(reply);
        }
        let specs = parsed
            .iter()
            .map(|t| ReadAccessSpecification {
                object_identifier: t.object_identifier,
                list_of_property_references: vec![PropertyReference {
                    property_identifier: t.property_identifier,
                    property_array_index: t.array_index,
                }],
            })
            .collect();
        let response = timeout(
            self.timeout,
            self.client
                .read_property_multiple(&self.destination_mac, specs),
        )
        .await;
        let ack = match response {
            Ok(Ok(ack)) => ack,
            failure => {
                let message = match failure {
                    Ok(Err(e)) => e.to_string(),
                    _ => "ReadPropertyMultiple timed out".into(),
                };
                reply.message = format!("{message}. No automatic fallback; choose Sequential reads explicitly if needed.");
                reply.properties = targets
                    .into_iter()
                    .map(|target| property(target, Err(RuntimeError::Operation(message.clone()))))
                    .collect();
                return Ok(reply);
            }
        };
        reply.message =
            "ReadPropertyMultiple; per-property outcomes, not an atomic snapshot".into();
        for (target, parsed) in targets.into_iter().zip(parsed) {
            let result = ack
                .list_of_read_access_results
                .iter()
                .filter(|r| r.object_identifier == parsed.object_identifier)
                .flat_map(|r| &r.list_of_results)
                .find(|r| {
                    r.property_identifier == parsed.property_identifier
                        && r.property_array_index == parsed.array_index
                });
            let value = match result {
                Some(r) if r.error.is_some() => Err(RuntimeError::Operation(format!(
                    "BACnet property error: {:?}",
                    r.error
                ))),
                Some(r) => r
                    .property_value
                    .as_ref()
                    .ok_or_else(|| RuntimeError::Operation("Missing property value".into()))
                    .and_then(|v| decode_property_values(v)),
                None => Err(RuntimeError::Operation(
                    "Property omitted from RPM response".into(),
                )),
            };
            reply.properties.push(property(target, value));
        }
        Ok(reply)
    }
}
