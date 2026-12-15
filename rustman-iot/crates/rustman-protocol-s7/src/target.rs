use rustman_iot_runtime::{Result, RuntimeError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum S7Area {
    Inputs,
    Outputs,
    Markers,
    DataBlock,
}

impl S7Area {
    pub const fn code(self) -> u8 {
        match self {
            Self::Inputs => 0x81,
            Self::Outputs => 0x82,
            Self::Markers => 0x83,
            Self::DataBlock => 0x84,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Inputs => "inputs",
            Self::Outputs => "outputs",
            Self::Markers => "markers",
            Self::DataBlock => "data-block",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum S7DataType {
    Bool,
    Byte,
    UInt16,
    Int16,
    UInt32,
    Int32,
    Float32,
    Float64,
    Bytes,
}

impl S7DataType {
    /// Parses a Siemens data-type name or common mnemonic.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is not a supported data type.
    pub fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "bool" | "bit" | "x" => Ok(Self::Bool),
            "byte" | "u8" | "b" => Ok(Self::Byte),
            "word" | "uint16" | "u16" | "w" => Ok(Self::UInt16),
            "int" | "int16" | "i16" => Ok(Self::Int16),
            "dword" | "uint32" | "u32" | "d" => Ok(Self::UInt32),
            "dint" | "int32" | "i32" => Ok(Self::Int32),
            "real" | "float" | "float32" | "f32" => Ok(Self::Float32),
            "lreal" | "double" | "float64" | "f64" => Ok(Self::Float64),
            "bytes" | "raw" => Ok(Self::Bytes),
            other => Err(RuntimeError::Operation(format!(
                "unsupported Siemens S7 data type '{other}'"
            ))),
        }
    }

    pub const fn width(self) -> usize {
        match self {
            Self::Bool | Self::Byte | Self::Bytes => 1,
            Self::UInt16 | Self::Int16 => 2,
            Self::UInt32 | Self::Int32 | Self::Float32 => 4,
            Self::Float64 => 8,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct S7Target {
    pub area: S7Area,
    pub db_number: u16,
    pub byte_offset: u32,
    pub bit_offset: u8,
    pub data_type: S7DataType,
}

impl S7Target {
    /// Parses a common Siemens symbolic address or a Rustman structured target.
    ///
    /// # Errors
    ///
    /// Returns an error when the area, address, bit, or data type is invalid.
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        if value.is_empty() {
            return Err(RuntimeError::Operation(
                "Siemens S7 target cannot be empty".into(),
            ));
        }
        if value.contains(':') {
            return parse_structured(value);
        }
        parse_symbolic(value)
    }

    /// Overrides the inferred data type when an operation supplies one explicitly.
    ///
    /// # Errors
    ///
    /// Returns an error when the explicit data type is unsupported.
    pub fn with_data_type(mut self, data_type: Option<&str>) -> Result<Self> {
        if let Some(data_type) = data_type {
            self.data_type = S7DataType::parse(data_type)?;
        }
        Ok(self)
    }
}

fn parse_structured(value: &str) -> Result<S7Target> {
    let parts = value.split(':').map(str::trim).collect::<Vec<_>>();
    let area = parse_area(parts.first().copied().unwrap_or_default())?;
    let (db_number, offset_index) = if area == S7Area::DataBlock {
        (parse_u16(parts.get(1), "data block number")?, 2)
    } else {
        (0, 1)
    };
    let byte_offset = parse_u32(parts.get(offset_index), "byte offset")?;
    let data_type = parts
        .get(offset_index + 1)
        .map_or(Ok(S7DataType::Bytes), |value| S7DataType::parse(value))?;
    let bit_offset = parts
        .get(offset_index + 2)
        .map_or(Ok(0), |value| parse_bit(value))?;
    if data_type != S7DataType::Bool && bit_offset != 0 {
        return Err(RuntimeError::Operation(
            "a Siemens S7 bit offset is only valid for bool targets".into(),
        ));
    }
    Ok(S7Target {
        area,
        db_number,
        byte_offset,
        bit_offset,
        data_type,
    })
}

fn parse_symbolic(value: &str) -> Result<S7Target> {
    let upper = value.trim().to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix("DB") {
        let (db, address) = rest.split_once('.').ok_or_else(|| {
            RuntimeError::Operation(
                "Siemens S7 DB targets use DB1.DBB0, DB1.DBW0, DB1.DBD0, or DB1.DBX0.0".into(),
            )
        })?;
        return parse_symbolic_address(
            S7Area::DataBlock,
            parse_number::<u16>(db, "data block number")?,
            address.strip_prefix("DB").unwrap_or(address),
        );
    }

    let (area, address) = match upper.as_bytes().first().copied() {
        Some(b'I') => (S7Area::Inputs, &upper[1..]),
        Some(b'Q') => (S7Area::Outputs, &upper[1..]),
        Some(b'M') => (S7Area::Markers, &upper[1..]),
        _ => {
            return Err(RuntimeError::Operation(format!(
                "unsupported Siemens S7 target '{value}'"
            )))
        }
    };
    parse_symbolic_address(area, 0, address)
}

fn parse_symbolic_address(area: S7Area, db_number: u16, value: &str) -> Result<S7Target> {
    let (data_type, address) = match value.as_bytes().first().copied() {
        Some(b'X') => (S7DataType::Bool, &value[1..]),
        Some(b'B') => (S7DataType::Byte, &value[1..]),
        Some(b'W') => (S7DataType::UInt16, &value[1..]),
        Some(b'D') => (S7DataType::UInt32, &value[1..]),
        Some(byte) if byte.is_ascii_digit() => {
            let data_type = if value.contains('.') {
                S7DataType::Bool
            } else {
                S7DataType::Byte
            };
            (data_type, value)
        }
        _ => {
            return Err(RuntimeError::Operation(format!(
                "invalid Siemens S7 address '{value}'"
            )))
        }
    };
    let (byte, bit) = address
        .split_once('.')
        .map_or((address, None), |(byte, bit)| (byte, Some(bit)));
    let byte_offset = parse_number::<u32>(byte, "byte offset")?;
    let bit_offset = bit.map_or(Ok(0), parse_bit)?;
    if data_type == S7DataType::Bool && bit.is_none() {
        return Err(RuntimeError::Operation(
            "Siemens S7 bool targets require a bit offset from 0 to 7".into(),
        ));
    }
    if data_type != S7DataType::Bool && bit.is_some() {
        return Err(RuntimeError::Operation(
            "only Siemens S7 bool targets may include a bit offset".into(),
        ));
    }
    Ok(S7Target {
        area,
        db_number,
        byte_offset,
        bit_offset,
        data_type,
    })
}

fn parse_area(value: &str) -> Result<S7Area> {
    match value.trim().to_ascii_lowercase().as_str() {
        "db" | "data-block" | "datablock" => Ok(S7Area::DataBlock),
        "i" | "input" | "inputs" => Ok(S7Area::Inputs),
        "q" | "output" | "outputs" => Ok(S7Area::Outputs),
        "m" | "marker" | "markers" | "memory" => Ok(S7Area::Markers),
        area => Err(RuntimeError::Operation(format!(
            "unsupported Siemens S7 area '{area}'"
        ))),
    }
}

fn parse_u16(value: Option<&&str>, label: &str) -> Result<u16> {
    parse_number(value.copied().unwrap_or_default(), label)
}

fn parse_u32(value: Option<&&str>, label: &str) -> Result<u32> {
    parse_number(value.copied().unwrap_or_default(), label)
}

fn parse_number<T>(value: &str, label: &str) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    value.parse::<T>().map_err(|error| {
        RuntimeError::Operation(format!("invalid Siemens S7 {label} '{value}': {error}"))
    })
}

fn parse_bit(value: &str) -> Result<u8> {
    let bit = parse_number::<u8>(value, "bit offset")?;
    if bit <= 7 {
        Ok(bit)
    } else {
        Err(RuntimeError::Operation(
            "Siemens S7 bit offset must be between 0 and 7".into(),
        ))
    }
}
