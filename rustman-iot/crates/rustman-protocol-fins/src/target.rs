use rustman_iot_runtime::{Result, RuntimeError};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FinsMemoryArea {
    CoreIo,
    Work,
    Holding,
    DataMemory,
    Auxiliary,
    Extended(u8),
}

impl FinsMemoryArea {
    pub const fn word_code(self) -> u8 {
        match self {
            Self::CoreIo => 0xB0,
            Self::Work => 0xB1,
            Self::Holding => 0xB2,
            Self::DataMemory => 0x82,
            Self::Auxiliary => 0xB3,
            Self::Extended(bank @ 0..=15) => 0xA0 + bank,
            Self::Extended(bank) => 0x60 + (bank - 16),
        }
    }

    pub const fn bit_code(self) -> u8 {
        match self {
            Self::CoreIo => 0x30,
            Self::Work => 0x31,
            Self::Holding => 0x32,
            Self::DataMemory => 0x02,
            Self::Auxiliary => 0x33,
            Self::Extended(bank @ 0..=15) => 0x20 + bank,
            Self::Extended(bank) => 0xE0 + (bank - 16),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::CoreIo => "cio",
            Self::Work => "work",
            Self::Holding => "holding",
            Self::DataMemory => "data-memory",
            Self::Auxiliary => "auxiliary",
            Self::Extended(_) => "extended-memory",
        }
    }

    pub fn from_code(code: u8) -> Option<(Self, bool)> {
        match code {
            0xB0 => Some((Self::CoreIo, false)),
            0xB1 => Some((Self::Work, false)),
            0xB2 => Some((Self::Holding, false)),
            0x82 => Some((Self::DataMemory, false)),
            0xB3 => Some((Self::Auxiliary, false)),
            0x30 => Some((Self::CoreIo, true)),
            0x31 => Some((Self::Work, true)),
            0x32 => Some((Self::Holding, true)),
            0x02 => Some((Self::DataMemory, true)),
            0x33 => Some((Self::Auxiliary, true)),
            0xA0..=0xAF => Some((Self::Extended(code - 0xA0), false)),
            0x60..=0x6F => Some((Self::Extended(code - 0x60 + 16), false)),
            0x20..=0x2F => Some((Self::Extended(code - 0x20), true)),
            0xE0..=0xEF => Some((Self::Extended(code - 0xE0 + 16), true)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FinsDataType {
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

impl FinsDataType {
    /// Parses a Rustman data-type name or common Omron mnemonic.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is unsupported.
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
                "unsupported Omron FINS data type '{other}'"
            ))),
        }
    }

    pub const fn width(self) -> usize {
        match self {
            Self::Bool => 1,
            Self::UInt16 | Self::Int16 | Self::Bytes => 2,
            Self::UInt32 | Self::Int32 | Self::Float32 => 4,
            Self::UInt64 | Self::Int64 | Self::Float64 => 8,
        }
    }

    pub const fn words(self) -> usize {
        self.width().div_ceil(2)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FinsTarget {
    pub area: FinsMemoryArea,
    pub word_address: u16,
    pub bit_offset: Option<u8>,
    pub data_type: FinsDataType,
}

impl FinsTarget {
    /// Parses IoTClient-style addresses such as `D100`, `CIO0.1`, and `E0.100`.
    /// Structured targets such as `dm:100:uint16` and `em:0:100:bool:1` are also accepted.
    ///
    /// # Errors
    ///
    /// Returns an error when the memory area, address, bit, or data type is invalid.
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        if value.is_empty() {
            return Err(RuntimeError::Operation(
                "Omron FINS target cannot be empty".into(),
            ));
        }
        if value.contains(':') {
            parse_structured(value)
        } else {
            parse_symbolic(value)
        }
    }

    /// Overrides the inferred data type while preserving bit-address validation.
    ///
    /// # Errors
    ///
    /// Returns an error when the explicit type conflicts with the target address.
    pub fn with_data_type(mut self, data_type: Option<&str>) -> Result<Self> {
        if let Some(data_type) = data_type {
            self.data_type = FinsDataType::parse(data_type)?;
        }
        match (self.data_type, self.bit_offset) {
            (FinsDataType::Bool, None) => Err(RuntimeError::Operation(
                "Omron FINS bool targets require a bit offset from 0 to 15".into(),
            )),
            (FinsDataType::Bool, Some(_)) | (_, None) => Ok(self),
            (_, Some(_)) => Err(RuntimeError::Operation(
                "only Omron FINS bool targets may include a bit offset".into(),
            )),
        }
    }

    pub const fn memory_code(self) -> u8 {
        if self.bit_offset.is_some() {
            self.area.bit_code()
        } else {
            self.area.word_code()
        }
    }
}

fn parse_structured(value: &str) -> Result<FinsTarget> {
    let parts = value.split(':').map(str::trim).collect::<Vec<_>>();
    let area_name = parts.first().copied().unwrap_or_default();
    let (area, address_index) = match area_name.to_ascii_lowercase().as_str() {
        "em" | "extended" | "extended-memory" => {
            let bank = parse_bank(parts.get(1).copied().unwrap_or_default())?;
            (FinsMemoryArea::Extended(bank), 2)
        }
        _ => (parse_area(area_name)?, 1),
    };
    let word_address = parse_u16(parts.get(address_index).copied(), "word address")?;
    let data_type = parts
        .get(address_index + 1)
        .map_or(Ok(FinsDataType::UInt16), |value| FinsDataType::parse(value))?;
    let bit_offset = parts
        .get(address_index + 2)
        .map(|value| parse_bit(value))
        .transpose()?;
    FinsTarget {
        area,
        word_address,
        bit_offset,
        data_type,
    }
    .with_data_type(None)
}

fn parse_symbolic(value: &str) -> Result<FinsTarget> {
    let upper = value.trim().to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix('E') {
        let segments = rest.split('.').collect::<Vec<_>>();
        if segments.len() < 2 || segments.len() > 3 {
            return Err(RuntimeError::Operation(
                "Omron FINS extended-memory targets use E0.100 or E0.100.1".into(),
            ));
        }
        let area = FinsMemoryArea::Extended(parse_bank(segments[0])?);
        return build_symbolic_target(area, segments[1], segments.get(2).copied());
    }

    let (area, address) = if let Some(address) = upper.strip_prefix("CIO") {
        (FinsMemoryArea::CoreIo, address)
    } else {
        match upper.as_bytes().first().copied() {
            Some(b'C') => (FinsMemoryArea::CoreIo, &upper[1..]),
            Some(b'W') => (FinsMemoryArea::Work, &upper[1..]),
            Some(b'H') => (FinsMemoryArea::Holding, &upper[1..]),
            Some(b'D') => (FinsMemoryArea::DataMemory, &upper[1..]),
            Some(b'A') => (FinsMemoryArea::Auxiliary, &upper[1..]),
            _ => {
                return Err(RuntimeError::Operation(format!(
                    "unsupported Omron FINS target '{value}'"
                )))
            }
        }
    };
    let (word, bit) = address
        .split_once('.')
        .map_or((address, None), |(word, bit)| (word, Some(bit)));
    build_symbolic_target(area, word, bit)
}

fn build_symbolic_target(
    area: FinsMemoryArea,
    word: &str,
    bit: Option<&str>,
) -> Result<FinsTarget> {
    let bit_offset = bit.map(parse_bit).transpose()?;
    Ok(FinsTarget {
        area,
        word_address: parse_number(word, "word address")?,
        bit_offset,
        data_type: if bit_offset.is_some() {
            FinsDataType::Bool
        } else {
            FinsDataType::UInt16
        },
    })
}

fn parse_area(value: &str) -> Result<FinsMemoryArea> {
    match value.trim().to_ascii_lowercase().as_str() {
        "c" | "cio" | "core-io" => Ok(FinsMemoryArea::CoreIo),
        "w" | "wr" | "work" => Ok(FinsMemoryArea::Work),
        "h" | "hr" | "holding" => Ok(FinsMemoryArea::Holding),
        "d" | "dm" | "data" | "data-memory" => Ok(FinsMemoryArea::DataMemory),
        "a" | "ar" | "aux" | "auxiliary" => Ok(FinsMemoryArea::Auxiliary),
        area => Err(RuntimeError::Operation(format!(
            "unsupported Omron FINS memory area '{area}'"
        ))),
    }
}

fn parse_bank(value: &str) -> Result<u8> {
    let value = value.trim().trim_start_matches("0x");
    let bank = u8::from_str_radix(value, 16).map_err(|error| {
        RuntimeError::Operation(format!(
            "invalid Omron FINS extended-memory bank '{value}': {error}"
        ))
    })?;
    if bank <= 0x1F {
        Ok(bank)
    } else {
        Err(RuntimeError::Operation(
            "Omron FINS extended-memory bank must be between 0 and 1F".into(),
        ))
    }
}

fn parse_u16(value: Option<&str>, label: &str) -> Result<u16> {
    parse_number(value.unwrap_or_default(), label)
}

fn parse_number<T>(value: &str, label: &str) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    value.parse::<T>().map_err(|error| {
        RuntimeError::Operation(format!("invalid Omron FINS {label} '{value}': {error}"))
    })
}

fn parse_bit(value: &str) -> Result<u8> {
    let bit = parse_number::<u8>(value, "bit offset")?;
    if bit <= 15 {
        Ok(bit)
    } else {
        Err(RuntimeError::Operation(
            "Omron FINS bit offset must be between 0 and 15".into(),
        ))
    }
}
