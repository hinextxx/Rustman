use async_trait::async_trait;
use plc_comm_slmp::{
    SlmpClient, SlmpConnectionOptions, SlmpFrameType, SlmpPlcProfile, SlmpTargetAddress,
    SlmpTransportMode,
};
use rustman_iot_api::{
    ConnectionOptions, DataValue, DiagnosticDirection, DiagnosticEvent, OperationKind,
    OperationRequest, OperationResponse, ProtocolId,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession, Result, RuntimeError};

use crate::target::{McDataType, McTarget};
use crate::value::{decode_bits, decode_words, encode_bits, encode_words};

const DEFAULT_PROFILE: SlmpPlcProfile = SlmpPlcProfile::QnU;

pub struct MitsubishiMcConnector;

pub struct MitsubishiMcClient {
    client: SlmpClient,
    endpoint: String,
    profile: SlmpPlcProfile,
}

#[async_trait]
impl ProtocolConnector for MitsubishiMcConnector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::MitsubishiMc
    }

    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>> {
        if options.endpoint.host.trim().is_empty() {
            return Err(RuntimeError::Connection(
                "Mitsubishi MC endpoint host cannot be empty".into(),
            ));
        }
        if options.timeout.is_zero() {
            return Err(RuntimeError::Connection(
                "Mitsubishi MC timeout must be greater than zero".into(),
            ));
        }
        let profile = connection_profile(&options)?;
        validate_requested_frame(&options, profile)?;
        let target = SlmpTargetAddress {
            network: endpoint_number(&options, "network", 0)?,
            station: endpoint_number(&options, "station", 0xFF)?,
            module_io: endpoint_number(&options, "module_io", 0x03FF)?,
            multidrop: endpoint_number(&options, "multidrop", 0)?,
        };
        let mut slmp_options = SlmpConnectionOptions::new(
            options.endpoint.host.clone(),
            options.endpoint.port,
            SlmpTransportMode::Tcp,
            target,
            profile,
        )
        .map_err(|error| map_connection_error(&error))?;
        slmp_options.timeout = options.timeout;
        slmp_options.monitoring_timer = endpoint_number(&options, "monitoring_timer", 0x0010)?;
        let endpoint = options.endpoint.authority();
        let client = SlmpClient::connect(slmp_options)
            .await
            .map_err(|error| map_connection_error(&error))?;
        Ok(Box::new(MitsubishiMcClient {
            client,
            endpoint,
            profile,
        }))
    }
}

#[async_trait]
impl ProtocolSession for MitsubishiMcClient {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::MitsubishiMc
    }

    async fn execute(&mut self, request: OperationRequest) -> Result<OperationResponse> {
        let data_type = text_option(&request, "data_type")?;
        let target = McTarget::parse(&request.target, self.profile, data_type.as_deref())?;
        let (value, action) = match request.operation {
            OperationKind::Read => (
                self.read(target, request.quantity.unwrap_or(1)).await?,
                "read",
            ),
            OperationKind::Write => (self.write(target, request.value.as_ref()).await?, "write"),
            operation => {
                return Err(RuntimeError::Operation(format!(
                    "Mitsubishi MC operation {operation:?} is not implemented yet"
                )))
            }
        };
        let diagnostics = vec![
            DiagnosticEvent {
                direction: DiagnosticDirection::Request,
                summary: format!(
                    "MC {action} {} via {} ({})",
                    request.target,
                    self.endpoint,
                    self.profile.canonical_name()
                ),
                raw: self.client.last_request_frame().await,
            },
            DiagnosticEvent {
                direction: DiagnosticDirection::Response,
                summary: format!("MC {action} response received"),
                raw: self.client.last_response_frame().await,
            },
        ];
        Ok(OperationResponse { value, diagnostics })
    }

    async fn disconnect(&mut self) -> Result<()> {
        self.client
            .close()
            .await
            .map_err(|error| map_connection_error(&error))
    }
}

impl MitsubishiMcClient {
    async fn read(&self, target: McTarget, quantity: u32) -> Result<DataValue> {
        let quantity = usize::try_from(quantity)
            .map_err(|_| RuntimeError::Operation("Mitsubishi MC read is too large".into()))?;
        if quantity == 0 {
            return Err(RuntimeError::Operation(
                "Mitsubishi MC read quantity must be greater than zero".into(),
            ));
        }
        if target.data_type == McDataType::Bool {
            let points = u16::try_from(quantity).map_err(|_| {
                RuntimeError::Operation("Mitsubishi MC bit reads cannot exceed 65535 points".into())
            })?;
            return self
                .client
                .read_bits(target.device, points)
                .await
                .map(decode_bits)
                .map_err(|error| map_operation_error(&error));
        }
        let words = target
            .data_type
            .words()
            .checked_mul(quantity)
            .ok_or_else(|| RuntimeError::Operation("Mitsubishi MC read is too large".into()))?;
        let points = u16::try_from(words).map_err(|_| {
            RuntimeError::Operation("Mitsubishi MC reads cannot exceed 65535 words".into())
        })?;
        let values = self
            .client
            .read_words_raw(target.device, points)
            .await
            .map_err(|error| map_operation_error(&error))?;
        decode_words(values, target.data_type, quantity)
    }

    async fn write(&self, target: McTarget, value: Option<&DataValue>) -> Result<DataValue> {
        let value = value.ok_or_else(|| {
            RuntimeError::Operation("Mitsubishi MC write requires a value".into())
        })?;
        if target.data_type == McDataType::Bool {
            let bits = encode_bits(value)?;
            self.client
                .write_bits(target.device, &bits)
                .await
                .map_err(|error| map_operation_error(&error))?;
        } else {
            let words = encode_words(value, target.data_type)?;
            self.client
                .write_words(target.device, &words)
                .await
                .map_err(|error| map_operation_error(&error))?;
        }
        Ok(value.clone())
    }
}

fn connection_profile(options: &ConnectionOptions) -> Result<SlmpPlcProfile> {
    let profile = options.endpoint.options.get("plc_profile");
    let frame = options.endpoint.options.get("frame");
    match profile {
        Some(profile) => parse_profile(profile),
        None if frame.is_some_and(|frame| frame.trim().eq_ignore_ascii_case("4e")) => {
            Ok(SlmpPlcProfile::QnUQj71E71100)
        }
        None => Ok(DEFAULT_PROFILE),
    }
}

fn parse_profile(value: &str) -> Result<SlmpPlcProfile> {
    let normalized = value.trim().to_ascii_lowercase();
    let profile = match normalized.as_str() {
        "iq-f" | "iqf" => Some(SlmpPlcProfile::IqF),
        "iq-r" | "iqr" => Some(SlmpPlcProfile::IqR),
        "iq-r-rj71en71" | "iqr-rj71en71" => Some(SlmpPlcProfile::IqRRj71En71),
        "iq-l" | "iql" => Some(SlmpPlcProfile::IqL),
        "qnu" | "qnu-3e" => Some(SlmpPlcProfile::QnU),
        "qnu-qj71e71-100" | "qnu-4e" => Some(SlmpPlcProfile::QnUQj71E71100),
        "qnudv" | "qnudv-3e" => Some(SlmpPlcProfile::QnUDV),
        "qnudv-qj71e71-100" | "qnudv-4e" => Some(SlmpPlcProfile::QnUDVQj71E71100),
        "lcpu" | "l" => Some(SlmpPlcProfile::LCpu),
        "lcpu-lj71e71-100" | "l-4e" => Some(SlmpPlcProfile::LCpuLj71E71100),
        _ => SlmpPlcProfile::parse_label(value.trim()),
    };
    profile.ok_or_else(|| {
        RuntimeError::Connection(format!("unsupported Mitsubishi MC PLC profile '{value}'"))
    })
}

fn validate_requested_frame(options: &ConnectionOptions, profile: SlmpPlcProfile) -> Result<()> {
    let Some(frame) = options.endpoint.options.get("frame") else {
        return Ok(());
    };
    let requested = match frame.trim().to_ascii_lowercase().as_str() {
        "3e" | "binary-3e" => SlmpFrameType::Frame3E,
        "4e" | "binary-4e" => SlmpFrameType::Frame4E,
        _ => {
            return Err(RuntimeError::Connection(format!(
                "unsupported Mitsubishi MC frame '{frame}'; expected 3E or 4E"
            )))
        }
    };
    if requested == profile.defaults().frame_type {
        Ok(())
    } else {
        Err(RuntimeError::Connection(format!(
            "Mitsubishi MC profile '{}' uses {:?}, not {:?}",
            profile.canonical_name(),
            profile.defaults().frame_type,
            requested
        )))
    }
}

fn endpoint_number<T>(options: &ConnectionOptions, key: &str, default: T) -> Result<T>
where
    T: TryFrom<u64> + Copy,
{
    let Some(value) = options.endpoint.options.get(key) else {
        return Ok(default);
    };
    let parsed = parse_u64(value).map_err(|error| {
        RuntimeError::Connection(format!(
            "Mitsubishi MC {key} must be a decimal or hexadecimal integer: {error}"
        ))
    })?;
    T::try_from(parsed)
        .map_err(|_| RuntimeError::Connection(format!("Mitsubishi MC {key} is out of range")))
}

fn parse_u64(value: &str) -> std::result::Result<u64, std::num::ParseIntError> {
    let value = value.trim();
    value.strip_prefix("0x").map_or_else(
        || value.parse::<u64>(),
        |value| u64::from_str_radix(value, 16),
    )
}

fn text_option(request: &OperationRequest, key: &str) -> Result<Option<String>> {
    match request.options.get(key) {
        None => Ok(None),
        Some(DataValue::Text(value)) => Ok(Some(value.clone())),
        Some(_) => Err(RuntimeError::Operation(format!(
            "Mitsubishi MC option '{key}' must be text"
        ))),
    }
}

fn map_connection_error(error: &plc_comm_slmp::SlmpError) -> RuntimeError {
    if is_timeout(error) {
        RuntimeError::Timeout
    } else {
        RuntimeError::Connection(error.to_string())
    }
}

fn map_operation_error(error: &plc_comm_slmp::SlmpError) -> RuntimeError {
    if is_timeout(error) {
        RuntimeError::Timeout
    } else {
        RuntimeError::Operation(error.to_string())
    }
}

fn is_timeout(error: &plc_comm_slmp::SlmpError) -> bool {
    error.to_string().to_ascii_lowercase().contains("timed out")
}
