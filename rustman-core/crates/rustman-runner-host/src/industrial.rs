//! Composition bridge to the existing isolated IoT worker and point-decoding policy.
use rustman_application::{
    domain::request::{
        IndustrialDefinition, IndustrialInput, OpcUaDefinition, PlcProtocol, PlcReadDefinition,
    },
    runner::industrial::{IndustrialReadPort, ReadFailure},
};
use rustman_iot_api::{
    BackendCommand, BackendResult, ConnectionOptions, DataValue, Endpoint, ProtocolId,
};
use rustman_iot_client::ChildBackendClient;
use std::{path::PathBuf, time::Duration};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
#[derive(Default)]
pub struct IndustrialBridge {
    active: Mutex<Option<ChildBackendClient>>,
}
#[async_trait::async_trait]
impl IndustrialReadPort for IndustrialBridge {
    async fn write_readback(
        &self,
        input: IndustrialDefinition,
        value: String,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>, ReadFailure> {
        self.modbus(input, Some(value), cancel).await
    }
    async fn read(
        &self,
        input: IndustrialInput,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>, ReadFailure> {
        match input {
            IndustrialInput::Plc(v) => self.plc(v, cancel).await,
            IndustrialInput::Modbus(v) => self.modbus(v, None, cancel).await,
            IndustrialInput::OpcUa(v) => self.opcua(v, None, None, cancel).await,
        }
    }
    async fn observe(
        &self,
        input: OpcUaDefinition,
        observations: u16,
        output: tokio::sync::mpsc::Sender<Vec<u8>>,
        cancel: CancellationToken,
    ) -> Result<(), ReadFailure> {
        self.opcua(input, Some(observations), Some(output), cancel)
            .await
            .map(|_| ())
    }
    async fn finish_step(&self) -> Result<(), &'static str> {
        if let Some(client) = self.active.lock().await.take() {
            if !matches!(
                tokio::time::timeout(Duration::from_secs(5), client.shutdown()).await,
                Ok(Ok(()))
            ) {
                return Err("Industrial worker shutdown was not acknowledged; run stopped");
            }
        }
        Ok(())
    }
}
mod opcua;
impl IndustrialBridge {
    async fn modbus(
        &self,
        input: IndustrialDefinition,
        write_value: Option<String>,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>, ReadFailure> {
        input.validate().map_err(|_| ReadFailure::Invalid)?;
        let rtu = input.transport == rustman_application::domain::request::industrial::ModbusTransport::Rtu;
        if rtu && write_value.is_some() { return Err(ReadFailure::Invalid); }
        let options = if rtu {
            rustman_iot_api::SerialSettings {
                device: input.serial.device.clone(), baud_rate: input.serial.baud_rate,
                parity: match input.serial.parity {
                    rustman_application::domain::request::serial::Parity::None => rustman_iot_api::SerialParity::None,
                    rustman_application::domain::request::serial::Parity::Even => rustman_iot_api::SerialParity::Even,
                    rustman_application::domain::request::serial::Parity::Odd => rustman_iot_api::SerialParity::Odd,
                }, stop_bits: input.serial.stop_bits, virtual_port: input.serial.virtual_port,
            }.options()
        } else { Default::default() };
        self.point(
            input,
            if rtu { ProtocolId::ModbusRtu } else { ProtocolId::ModbusTcp },
            options,
            write_value,
            cancel,
        )
        .await
    }
    async fn plc(
        &self,
        input: PlcReadDefinition,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>, ReadFailure> {
        input.validate().map_err(|_| ReadFailure::Invalid)?;
        let protocol = match input.protocol {
            PlcProtocol::SiemensS7 => ProtocolId::SiemensS7,
            PlcProtocol::OmronFins => ProtocolId::OmronFins,
            PlcProtocol::MitsubishiMc => ProtocolId::MitsubishiMc,
            PlcProtocol::EthernetIp => ProtocolId::EthernetIp,
        };
        let mut definition = IndustrialDefinition {
            host: input.host,
            port: input.port,
            timeout_ms: input.timeout_ms,
            ..Default::default()
        };
        definition.point.target = input.target;
        definition.point.data_type = input.data_type;
        definition.point.word_order = input.word_order;
        definition.point.byte_swap = input.byte_swap;
        self.point(definition, protocol, input.options, None, cancel)
            .await
    }
    async fn point(
        &self,
        input: IndustrialDefinition,
        protocol: ProtocolId,
        options: std::collections::BTreeMap<String, String>,
        write_value: Option<String>,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>, ReadFailure> {
        // PLC definitions were validated before adapting their point fields; a
        // DINT/REAL PLC point must not pass through Modbus-only type admission.
        if matches!(protocol, ProtocolId::ModbusTcp | ProtocolId::ModbusRtu) {
            input.validate().map_err(|_| ReadFailure::Invalid)?;
        }
        let point = rustman_iot_application::Point {
            id: "scenario-point".into(),
            name: "Scenario point".into(),
            enabled: true,
            target: input.point.target,
            count: input.point.count,
            data_type: input.point.data_type,
            unit: input.point.unit,
            address_base: input.point.address_base,
            byte_swap: input.point.byte_swap,
            word_order: input.point.word_order,
            scale: input.point.scale,
            offset: input.point.offset,
        };
        let request = point
            .read_request(&protocol)
            .map_err(|_| ReadFailure::Invalid)?;
        let write = write_value
            .as_ref()
            .map(|value| {
                rustman_iot_application::preview_point_write(&point, &protocol, value, true)
            })
            .transpose()
            .map_err(|_| ReadFailure::Invalid)?;
        let mut owner = self.active.lock().await;
        if owner.is_some() {
            return Err(ReadFailure::Unavailable);
        }
        if cancel.is_cancelled() {
            return Err(ReadFailure::Canceled);
        }
        *owner = Some(
            ChildBackendClient::spawn(worker_path().ok_or(ReadFailure::Unavailable)?)
                .map_err(|_| ReadFailure::Unavailable)?,
        );
        let client = owner.as_mut().ok_or(ReadFailure::Unavailable)?;
        let mut endpoint = Endpoint::new(input.host, input.port);
        endpoint.options = options;
        if matches!(protocol, ProtocolId::ModbusTcp | ProtocolId::ModbusRtu) {
            endpoint
                .options
                .insert("unit_id".into(), input.point.unit.to_string());
        }
        let exchange = async {
            let BackendResult::Connected { session_id } = client
                .request(BackendCommand::Connect {
                    protocol: protocol.clone(),
                    options: ConnectionOptions::new(
                        endpoint,
                        Duration::from_millis(input.timeout_ms),
                    ),
                })
                .await
                .map_err(map_error)?
            else {
                return Err(ReadFailure::Transport);
            };
            if let Some(write) = &write {
                if !matches!(
                    client
                        .request(BackendCommand::Execute {
                            session_id: session_id.clone(),
                            request: write.write.clone()
                        })
                        .await
                        .map_err(map_error)?,
                    BackendResult::Operation(_)
                ) {
                    return Err(ReadFailure::Transport);
                }
            }
            let BackendResult::Operation(response) = client
                .request(BackendCommand::Execute {
                    session_id: session_id.clone(),
                    request,
                })
                .await
                .map_err(map_error)?
            else {
                return Err(ReadFailure::Transport);
            };
            if let Some(write) = &write {
                if !write.write.value.as_ref().is_some_and(|expected| {
                    rustman_iot_application::read_back_matches(expected, &response.value)
                }) {
                    return Err(ReadFailure::ReadbackMismatch);
                }
            }
            let decoded = point
                .decode(&protocol, &response.value)
                .map_err(|_| ReadFailure::Invalid)?;
            let body = serde_json::to_vec(
                &serde_json::json!({"value":plain(&decoded)?,"raw":plain(&response.value)?}),
            )
            .map_err(|_| ReadFailure::Invalid)?;
            if !matches!(
                client
                    .request(BackendCommand::Disconnect { session_id })
                    .await
                    .map_err(map_error)?,
                BackendResult::Disconnected
            ) {
                return Err(ReadFailure::Transport);
            }
            Ok(body)
        };
        tokio::select! {biased; ()=cancel.cancelled()=>Err(ReadFailure::Canceled),result=tokio::time::timeout(Duration::from_millis(input.timeout_ms),exchange)=>result.unwrap_or(Err(ReadFailure::TimedOut))}
    }
}
fn worker_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RUSTMAN_IOTD_PATH").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    let exe = std::env::current_exe().ok()?;
    let directory = exe.parent()?;
    let name = if cfg!(windows) {
        "rustman-iotd.exe"
    } else {
        "rustman-iotd"
    };
    [
        directory.join(name),
        directory.join("../Helpers").join(name),
    ]
    .into_iter()
    .find(|p| p.is_file())
}
fn map_error(error: rustman_iot_client::ClientError) -> ReadFailure {
    use rustman_iot_api::BackendFailureKind;
    match error {
        rustman_iot_client::ClientError::Backend {
            kind: BackendFailureKind::Timeout,
            ..
        } => ReadFailure::TimedOut,
        rustman_iot_client::ClientError::Backend {
            kind: BackendFailureKind::InvalidRequest,
            ..
        } => ReadFailure::Invalid,
        _ => ReadFailure::Transport,
    }
}
fn plain(value: &DataValue) -> Result<serde_json::Value, ReadFailure> {
    Ok(match value {
        DataValue::Boolean(v) => (*v).into(),
        DataValue::Unsigned(v) => (*v).into(),
        DataValue::Signed(v) => (*v).into(),
        DataValue::Float(v) => serde_json::Number::from_f64(*v)
            .ok_or(ReadFailure::Invalid)?
            .into(),
        DataValue::Text(v) => v.clone().into(),
        DataValue::Bytes(v) => serde_json::json!(v),
        DataValue::List(v) => {
            serde_json::Value::Array(v.iter().map(plain).collect::<Result<_, _>>()?)
        }
        DataValue::Object(v) => serde_json::Value::Object(
            v.iter()
                .map(|(k, v)| plain(v).map(|v| (k.clone(), v)))
                .collect::<Result<_, _>>()?,
        ),
        DataValue::Null => serde_json::Value::Null,
    })
}
