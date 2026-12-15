//! Shared industrial navigation identity, independent of profile storage and views.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum IndustrialMode {
    #[default]
    Modbus = 0,
    OpcUa = 1,
    EthernetIp = 2,
    Bacnet = 3,
    SiemensS7 = 4,
    OmronFins = 5,
    MitsubishiMc = 6,
    Iec104 = 7,
    Dlt645 = 8,
    Snmp = 9,
}

impl IndustrialMode {
    pub(crate) fn supports_simulation(self) -> bool {
        rustman_iot_api::simulation::SimulationCapabilities::for_protocol(self.key()).is_some()
    }

    pub(crate) const ALL: [Self; 10] = [
        Self::Modbus,
        Self::OpcUa,
        Self::EthernetIp,
        Self::Bacnet,
        Self::SiemensS7,
        Self::OmronFins,
        Self::MitsubishiMc,
        Self::Iec104,
        Self::Dlt645,
        Self::Snmp,
    ];

    // Generic profile-backed services; SNMP uses a separate typed, credential-free definition.
    pub(crate) const SERVICES: [Self; 9] = [Self::Modbus, Self::OpcUa, Self::EthernetIp, Self::Bacnet, Self::SiemensS7, Self::OmronFins, Self::MitsubishiMc, Self::Iec104, Self::Dlt645];

    pub(crate) fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Modbus => "modbus",
            Self::OpcUa => "opcua",
            Self::EthernetIp => "ethernet-ip",
            Self::Bacnet => "bacnet",
            Self::SiemensS7 => "siemens-s7",
            Self::OmronFins => "omron-fins",
            Self::MitsubishiMc => "mitsubishi-mc",
            Self::Iec104 => "iec104",
            Self::Dlt645 => "dlt645",
            Self::Snmp => "snmp",
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Modbus => "Modbus",
            Self::OpcUa => "OPC UA",
            Self::EthernetIp => "EtherNet/IP",
            Self::Bacnet => "BACnet/IP",
            Self::SiemensS7 => "Siemens S7",
            Self::OmronFins => "Omron FINS",
            Self::MitsubishiMc => "Mitsubishi MC",
            Self::Iec104 => "IEC 104",
            Self::Dlt645 => "DL/T 645",
            Self::Snmp => "SNMP",
        }
    }
}
