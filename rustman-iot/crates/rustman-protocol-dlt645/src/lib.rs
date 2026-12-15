//! Bounded read-only integration around unchanged upstream framing APIs.
mod simulator;
mod transport;
pub use simulator::Dlt645Simulator;

use async_trait::async_trait;
use dlt645_2007::{
    Address, ApplicationBody, ApplicationLayer, ControlCode, DataIdentifier, Direction, Frame,
    FunctionCode,
};
use rustman_iot_api::{
    dlt645::{Dlt645Connection, Dlt645Read, Dlt645Reading},
    ConnectionOptions, DataValue, OperationRequest, OperationResponse, ProtocolId,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession, Result, RuntimeError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use transport::Stream;

pub struct Dlt645Connector;
struct Session {
    stream: Option<Stream>,
    timeout: Duration,
}

#[async_trait]
impl ProtocolConnector for Dlt645Connector {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::Dlt645
    }
    async fn connect(&self, options: ConnectionOptions) -> Result<Box<dyn ProtocolSession>> {
        let config = Dlt645Connection::from_options(&options).map_err(RuntimeError::Connection)?;
        let stream = tokio::time::timeout(options.timeout, transport::open(&config))
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(RuntimeError::Connection)?;
        Ok(Box::new(Session {
            stream: Some(stream),
            timeout: options.timeout,
        }))
    }
}

#[async_trait]
impl ProtocolSession for Session {
    fn protocol(&self) -> ProtocolId {
        ProtocolId::Dlt645
    }
    async fn execute(&mut self, request: OperationRequest) -> Result<OperationResponse> {
        let read = Dlt645Read::from_request(&request).map_err(RuntimeError::Operation)?;
        // Taking ownership before await closes the transport even when this future is cancelled.
        let mut stream = self.stream.take().ok_or_else(|| {
            RuntimeError::Operation("Session closed; reconnect explicitly".into())
        })?;
        let reading = tokio::time::timeout(self.timeout, read_once(&mut stream, &read))
            .await
            .map_err(|_| {
                RuntimeError::Operation(
                    "Read timed out; session closed. Reconnect explicitly".into(),
                )
            })?
            .map_err(|e| {
                RuntimeError::Operation(format!("{e}; session closed. Reconnect explicitly"))
            })?;
        self.stream = Some(stream);
        Ok(OperationResponse {
            value: DataValue::Text(
                serde_json::to_string(&reading)
                    .map_err(|e| RuntimeError::Operation(e.to_string()))?,
            ),
            diagnostics: Vec::new(),
        })
    }
    async fn disconnect(&mut self) -> Result<()> {
        self.stream = None;
        Ok(())
    }
}

async fn read_once(
    stream: &mut Stream,
    read: &Dlt645Read,
) -> std::result::Result<Dlt645Reading, String> {
    let frame = Frame {
        address: Address::from_decimal_str(&read.meter).map_err(|e| e.to_string())?,
        control: ControlCode::master_request(FunctionCode::ReadData),
        payload: Vec::new(),
    };
    let application = ApplicationLayer {
        function: FunctionCode::ReadData,
        body: ApplicationBody::ReadRequest {
            identifiers: vec![DataIdentifier::from_u32(read.identifier)],
        },
    };
    let bytes = dlt645_2007::encode_message(&frame, &application, true);
    stream.write_all(&bytes).await.map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())?;
    let mut buffered = Vec::new();
    let response = transport::receive(stream, &mut buffered).await?;
    if !buffered.is_empty() {
        return Err("Unexpected trailing response data".into());
    }
    if response.address != frame.address
        || response.control.direction != Direction::SlaveToMaster
        || response.control.function != FunctionCode::ReadData
    {
        return Err("Response address, direction or function did not match the read".into());
    }
    if response.control.to_byte() != 0x91 {
        return Err(format!(
            "Meter error or unsupported follow-up frame (control 0x{:02X})",
            response.control.to_byte()
        ));
    }
    let body = ApplicationBody::parse(&response.payload, FunctionCode::ReadData, false)
        .map_err(|e| e.to_string())?;
    let ApplicationBody::ReadResponse { mut items } = body else {
        return Err("Missing response value".into());
    };
    if items.len() != 1 || items[0].identifier.to_u32() != read.identifier {
        return Err("Response identifier did not match the read".into());
    }
    let item = items.remove(0);
    // The unchanged upstream dictionary performs scaling; Rustman admits qualified entries.
    let (value, unit) = if let Some(format) = rustman_iot_api::dlt645::numeric_identifier(read.identifier) {
        if item.raw_data.len() != format.data_bytes {
            return Err(format!("{} requires {} BCD bytes", format.label, format.data_bytes));
        }
        proto_common::bcd::decode(&item.raw_data).map_err(|e| e.to_string())?;
        let app = ApplicationLayer::decode(
            &response.payload,
            FunctionCode::ReadData,
            Direction::SlaveToMaster,
            false,
            "dlt645-2007",
            "",
        )
        .map_err(|e| e.to_string())?;
        let ApplicationBody::ReadResponse { items } = app.body else {
            return Err("Missing decoded scalar".into());
        };
        let value = items[0]
            .parsed_value
            .as_ref()
            .and_then(dlt645_2007::FieldValue::as_float)
            .filter(|v| v.is_finite())
            .ok_or("Qualified dictionary entry did not return a numeric value")?;
        (Some(value), Some(format.unit.into()))
    } else {
        (None, None)
    };
    Ok(Dlt645Reading {
        meter: read.meter.clone(),
        identifier: read.identifier,
        raw: item.raw_data,
        value,
        unit,
        received_unix_ms: u64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
        )
        .unwrap_or(u64::MAX),
    })
}
