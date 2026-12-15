use std::{future::Future, pin::Pin};

use rustman_iot_api::{SerialSettings, SimulatorEvent};
use rustman_iot_simulator::{SimulatorError, SimulatorEventLog, SimulatorHandle};
use tokio_modbus::{server::Service, ExceptionCode, Response, SlaveRequest};
use tokio_serial::SerialStream;

use crate::{simulator::ModbusService, ModbusSimulatorConfig, ModbusSimulatorStartError};

/// A serial endpoint owns the same register service as the TCP simulator.
pub struct ModbusRtuSimulator {
    memories: std::sync::Arc<std::collections::HashMap<u8, crate::ModbusMemory>>,
    settings: SerialSettings,
    events: SimulatorEventLog,
    handle: SimulatorHandle<SerialSettings>,
}

impl ModbusRtuSimulator {
    /// Opens an exclusive serial endpoint and starts the configured register service.
    ///
    /// # Errors
    /// Returns framing, device ownership and register configuration errors.
    pub async fn start(
        settings: SerialSettings,
        config: ModbusSimulatorConfig,
    ) -> Result<Self, ModbusSimulatorStartError> {
        let service = ModbusService::rtu(&config).await?;
        let stream = crate::serial::open(&settings)
            .map_err(|error| ModbusSimulatorStartError::Profile(error.to_string()))?;
        Ok(Self::from_service(stream, settings, service))
    }

    /// Attaches an owned serial stream, including a pseudo terminal for loopback tests.
    ///
    /// # Errors
    /// Returns an error for invalid device/register configurations.
    pub async fn attach(
        stream: SerialStream,
        settings: SerialSettings,
        config: ModbusSimulatorConfig,
    ) -> Result<Self, ModbusSimulatorStartError> {
        let service = ModbusService::rtu(&config).await?;
        Ok(Self::from_service(stream, settings, service))
    }

    fn from_service(stream: SerialStream, settings: SerialSettings, service: ModbusService) -> Self {
        let events = service.events();
        let memories = service.memories();
        let handle =
            SimulatorHandle::spawn_cancellable(settings.clone(), move |cancel| async move {
                tokio_modbus::server::rtu::Server::new(stream)
                    .serve_until(RtuService(service), cancel.cancelled_owned())
                    .await
                    .map_err(|error| SimulatorError::Task(error.to_string()))?;
                Ok(())
            });
        Self {
            memories,
            settings,
            events,
            handle,
        }
    }

    pub fn settings(&self) -> &SerialSettings {
        &self.settings
    }
    /// Retains the same unit model used by the serial service.
    /// # Errors
    /// Rejects invalid unit mappings.
    pub fn simulation_target(&self, devices: &[rustman_iot_api::SimulatorDevice]) -> Result<std::sync::Arc<dyn rustman_iot_simulator::simulation::SimulationTarget>, String> {
        crate::simulation::target(self.memories.clone(), devices)
    }
    pub fn events_after(&self, cursor: u64, limit: usize) -> Vec<SimulatorEvent> {
        self.events.events_after(cursor, limit)
    }
    /// Stops the server and releases the serial device before returning.
    ///
    /// # Errors
    /// Returns a server task failure.
    pub async fn shutdown(&self) -> Result<(), SimulatorError> {
        self.handle.shutdown().await
    }
}

struct RtuService(ModbusService);
impl Service for RtuService {
    type Request = SlaveRequest<'static>;
    type Response = Option<Response>;
    type Exception = ExceptionCode;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Exception>> + Send>>;
    fn call(&self, request: Self::Request) -> Self::Future {
        if !self.0.has_unit(request.slave) || request.slave == 0 {
            // This scoped simulator does not implement broadcast writes.
            return Box::pin(async { Ok(None) });
        }
        let response = self.0.call(request);
        Box::pin(async move { response.await.map(Some) })
    }
}
