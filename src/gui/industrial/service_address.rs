use rustman_iot_api::{ProtocolId, SimulatorInfo, dlt645::{Dlt645Connection, Dlt645Transport}};

/// Render the actual listening address without exposing connection credentials.
pub(crate) fn service_address(service: &SimulatorInfo) -> Result<String, String> {
    let endpoint = &service.endpoint;
    if service.protocol == ProtocolId::ModbusRtu {
        return endpoint.options.get("device").filter(|device| !device.is_empty())
            .cloned().ok_or_else(|| "The service did not report a serial device".into());
    }
    if service.protocol == ProtocolId::Dlt645 {
        let config: Dlt645Connection = serde_json::from_str(
            endpoint.options.get("dlt645").ok_or("Missing DL/T 645 service address")?
        ).map_err(|_| "Invalid DL/T 645 service address")?;
        return Ok(match config.transport {
            Dlt645Transport::Tcp { host, port } => authority(&host, port),
            Dlt645Transport::Serial { settings } => settings.device,
        });
    }
    let address = authority(&endpoint.host, endpoint.port);
    if service.protocol == ProtocolId::OpcUa {
        let path = endpoint.options.get("path").map_or("/", String::as_str);
        Ok(format!("opc.tcp://{address}/{}", path.trim_start_matches('/')))
    } else {
        Ok(address)
    }
}

fn authority(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}
