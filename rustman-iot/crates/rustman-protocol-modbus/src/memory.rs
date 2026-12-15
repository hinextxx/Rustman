use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::RwLock;

const DEFAULT_ADDRESS_SPACE_SIZE: usize = 65_536;

#[derive(Clone, Debug)]
pub struct ModbusMemory {
    inner: Arc<RwLock<MemoryMap>>,
    size: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ModbusScenario {
    #[serde(default)]
    pub coils: BTreeMap<u16, bool>,
    #[serde(default)]
    pub discrete_inputs: BTreeMap<u16, bool>,
    #[serde(default)]
    pub input_registers: BTreeMap<u16, u16>,
    #[serde(default)]
    pub holding_registers: BTreeMap<u16, u16>,
}

#[derive(Debug)]
struct MemoryMap {
    coils: Vec<bool>,
    discrete_inputs: Vec<bool>,
    input_registers: Vec<u16>,
    holding_registers: Vec<u16>,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum MemoryError {
    #[error("address range is outside the configured Modbus memory")]
    OutOfRange,
}

impl Default for ModbusMemory {
    fn default() -> Self {
        Self::with_size(DEFAULT_ADDRESS_SPACE_SIZE)
    }
}

impl ModbusMemory {
    /// Creates four Modbus address spaces with the same fixed size.
    pub fn with_size(size: usize) -> Self {
        Self {
            size,
            inner: Arc::new(RwLock::new(MemoryMap {
                coils: vec![false; size],
                discrete_inputs: vec![false; size],
                input_registers: vec![0; size],
                holding_registers: vec![0; size],
            })),
        }
    }

    pub fn size(&self) -> usize { self.size }

    /// Applies deterministic simulator seed values.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::OutOfRange`] when any scenario address is unavailable.
    pub async fn apply_scenario(&self, scenario: &ModbusScenario) -> Result<(), MemoryError> {
        for (&address, &value) in &scenario.coils {
            self.write_coils(address, &[value]).await?;
        }
        for (&address, &value) in &scenario.discrete_inputs {
            self.set_discrete_inputs(address, &[value]).await?;
        }
        for (&address, &value) in &scenario.input_registers {
            self.set_input_registers(address, &[value]).await?;
        }
        for (&address, &value) in &scenario.holding_registers {
            self.write_holding_registers(address, &[value]).await?;
        }
        Ok(())
    }

    /// Reads a contiguous coil range.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::OutOfRange`] when the range exceeds the configured space.
    pub async fn read_coils(&self, address: u16, quantity: u16) -> Result<Vec<bool>, MemoryError> {
        read_slice(&self.inner.read().await.coils, address, quantity)
    }

    /// Writes a contiguous coil range atomically.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::OutOfRange`] when the range exceeds the configured space.
    pub async fn write_coils(&self, address: u16, values: &[bool]) -> Result<(), MemoryError> {
        write_slice(&mut self.inner.write().await.coils, address, values)
    }

    /// Reads a contiguous discrete-input range.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::OutOfRange`] when the range exceeds the configured space.
    pub async fn read_discrete_inputs(
        &self,
        address: u16,
        quantity: u16,
    ) -> Result<Vec<bool>, MemoryError> {
        read_slice(&self.inner.read().await.discrete_inputs, address, quantity)
    }

    /// Sets simulator-owned discrete inputs atomically.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::OutOfRange`] when the range exceeds the configured space.
    pub async fn set_discrete_inputs(
        &self,
        address: u16,
        values: &[bool],
    ) -> Result<(), MemoryError> {
        write_slice(
            &mut self.inner.write().await.discrete_inputs,
            address,
            values,
        )
    }

    /// Reads a contiguous input-register range.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::OutOfRange`] when the range exceeds the configured space.
    pub async fn read_input_registers(
        &self,
        address: u16,
        quantity: u16,
    ) -> Result<Vec<u16>, MemoryError> {
        read_slice(&self.inner.read().await.input_registers, address, quantity)
    }

    /// Sets simulator-owned input registers atomically.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::OutOfRange`] when the range exceeds the configured space.
    pub async fn set_input_registers(
        &self,
        address: u16,
        values: &[u16],
    ) -> Result<(), MemoryError> {
        write_slice(
            &mut self.inner.write().await.input_registers,
            address,
            values,
        )
    }

    /// Reads a contiguous holding-register range.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::OutOfRange`] when the range exceeds the configured space.
    pub async fn read_holding_registers(
        &self,
        address: u16,
        quantity: u16,
    ) -> Result<Vec<u16>, MemoryError> {
        read_slice(
            &self.inner.read().await.holding_registers,
            address,
            quantity,
        )
    }

    /// Writes a contiguous holding-register range atomically.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::OutOfRange`] when the range exceeds the configured space.
    pub async fn write_holding_registers(
        &self,
        address: u16,
        values: &[u16],
    ) -> Result<(), MemoryError> {
        write_slice(
            &mut self.inner.write().await.holding_registers,
            address,
            values,
        )
    }
}

fn checked_range(
    len: usize,
    address: u16,
    quantity: usize,
) -> Result<std::ops::Range<usize>, MemoryError> {
    let start = usize::from(address);
    let end = start.checked_add(quantity).ok_or(MemoryError::OutOfRange)?;
    (end <= len)
        .then_some(start..end)
        .ok_or(MemoryError::OutOfRange)
}

fn read_slice<T: Copy>(values: &[T], address: u16, quantity: u16) -> Result<Vec<T>, MemoryError> {
    let range = checked_range(values.len(), address, usize::from(quantity))?;
    Ok(values[range].to_vec())
}

fn write_slice<T: Copy>(
    destination: &mut [T],
    address: u16,
    values: &[T],
) -> Result<(), MemoryError> {
    let range = checked_range(destination.len(), address, values.len())?;
    destination[range].copy_from_slice(values);
    Ok(())
}
