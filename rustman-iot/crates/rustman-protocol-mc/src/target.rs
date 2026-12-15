use plc_comm_slmp::{SlmpAddress, SlmpDeviceAddress, SlmpPlcProfile};
use rustman_iot_runtime::{Result, RuntimeError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum McDataType {
    Bool,
    UInt16,
    Int16,
    UInt32,
    Int32,
    UInt64,
    Int64,
    Float32,
    Float64,
    Bytes,
}

impl McDataType {
    /// Parses Rustman scalar names and common Mitsubishi mnemonics.
    ///
    /// # Errors
    ///
    /// Returns an error when the type is not supported by the MC adapter.
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "bool" | "bit" => Ok(Self::Bool),
            "word" | "uint16" | "u16" => Ok(Self::UInt16),
            "int" | "int16" | "i16" => Ok(Self::Int16),
            "dword" | "uint32" | "u32" => Ok(Self::UInt32),
            "dint" | "int32" | "i32" => Ok(Self::Int32),
            "uint64" | "u64" => Ok(Self::UInt64),
            "int64" | "i64" => Ok(Self::Int64),
            "real" | "float" | "float32" | "f32" => Ok(Self::Float32),
            "lreal" | "double" | "float64" | "f64" => Ok(Self::Float64),
            "bytes" | "raw" => Ok(Self::Bytes),
            other => Err(RuntimeError::Operation(format!(
                "unsupported Mitsubishi MC data type '{other}'"
            ))),
        }
    }

    pub const fn words(self) -> usize {
        match self {
            Self::Bool => 0,
            Self::UInt16 | Self::Int16 | Self::Bytes => 1,
            Self::UInt32 | Self::Int32 | Self::Float32 => 2,
            Self::UInt64 | Self::Int64 | Self::Float64 => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct McTarget {
    pub device: SlmpDeviceAddress,
    pub data_type: McDataType,
}

impl McTarget {
    /// Parses an IoTClient-style MC address such as `D100`, `M10`, or `W1A`.
    ///
    /// # Errors
    ///
    /// Returns an error when the address, profile, or requested scalar type is invalid.
    pub fn parse(value: &str, profile: SlmpPlcProfile, data_type: Option<&str>) -> Result<Self> {
        let value = value.trim();
        if value.is_empty() {
            return Err(RuntimeError::Operation(
                "Mitsubishi MC target cannot be empty".into(),
            ));
        }
        let device =
            SlmpAddress::parse(value, profile).map_err(|error| map_address_error(&error))?;
        let data_type = data_type.map_or_else(
            || {
                if device.code().is_bit_device() {
                    Ok(McDataType::Bool)
                } else {
                    Ok(McDataType::UInt16)
                }
            },
            McDataType::parse,
        )?;
        if device.code().is_bit_device() && data_type != McDataType::Bool {
            return Err(RuntimeError::Operation(format!(
                "Mitsubishi MC bit device '{}' requires bool data",
                device.code()
            )));
        }
        if device.code().is_word_device() && data_type == McDataType::Bool {
            return Err(RuntimeError::Operation(format!(
                "Mitsubishi MC word device '{}' cannot use direct bool access",
                device.code()
            )));
        }
        Ok(Self { device, data_type })
    }
}

fn map_address_error(error: &plc_comm_slmp::SlmpError) -> RuntimeError {
    RuntimeError::Operation(error.to_string())
}
