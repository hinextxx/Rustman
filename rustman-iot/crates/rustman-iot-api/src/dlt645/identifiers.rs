//! Admitted scalar dictionary entries, not a general DL/T 645 dictionary.
pub struct NumericIdentifier {
    pub identifier: u32,
    pub label: &'static str,
    pub data_bytes: usize,
    pub decimals: usize,
    pub unit: &'static str,
}

pub const NUMERIC_IDENTIFIERS: &[NumericIdentifier] = &[
    NumericIdentifier {
        identifier: 0x0001_0000,
        label: "Forward active energy",
        data_bytes: 4,
        decimals: 2,
        unit: "kWh",
    },
    NumericIdentifier {
        identifier: 0x0002_0000,
        label: "Reverse active energy",
        data_bytes: 4,
        decimals: 2,
        unit: "kWh",
    },
    NumericIdentifier {
        identifier: 0x0201_0100,
        label: "Phase A voltage",
        data_bytes: 2,
        decimals: 1,
        unit: "V",
    },
    NumericIdentifier {
        identifier: 0x0201_0200,
        label: "Phase B voltage",
        data_bytes: 2,
        decimals: 1,
        unit: "V",
    },
    NumericIdentifier {
        identifier: 0x0201_0300,
        label: "Phase C voltage",
        data_bytes: 2,
        decimals: 1,
        unit: "V",
    },
    NumericIdentifier {
        identifier: 0x0280_0002,
        label: "Frequency",
        data_bytes: 2,
        decimals: 2,
        unit: "Hz",
    },
];

pub fn numeric_identifier(identifier: u32) -> Option<&'static NumericIdentifier> {
    NUMERIC_IDENTIFIERS
        .iter()
        .find(|entry| entry.identifier == identifier)
}
