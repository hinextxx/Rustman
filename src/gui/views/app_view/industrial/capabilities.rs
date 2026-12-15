//! Presentation of qualified service behavior, not a new protocol capability catalog.
use super::IndustrialMode;

pub(in crate::gui::views::app_view) fn editable_access(mode: IndustrialMode) -> bool {
    matches!(mode, IndustrialMode::Modbus | IndustrialMode::OpcUa |
        IndustrialMode::Iec104 | IndustrialMode::OmronFins | IndustrialMode::MitsubishiMc)
}

pub(in crate::gui::views::app_view) fn service_limits(mode: IndustrialMode) -> &'static str {
    match mode {
        IndustrialMode::Snmp => "SNMP client only; no qualified product agent service yet.",
        IndustrialMode::Modbus => "Read-only points reject remote writes across their full address span. Unconfigured memory stays writable; local generation is independent.",
        IndustrialMode::OpcUa => "Point access controls remote writes. Local updates enter native notifications; delivery to every subscriber is not guaranteed.",
        IndustrialMode::Iec104 => "Remote controls require writable points and station enablement. Local updates can notify peers; local observed-value readback is unavailable.",
        IndustrialMode::OmronFins | IndustrialMode::MitsubishiMc => "Read-only ranges protect remote writes. Local generation is independent; clients observe values by reading, not push notifications.",
        IndustrialMode::Bacnet => "Access metadata is not a verified remote-write ACL. Generated values require writable objects; generated COV notifications are unavailable.",
        IndustrialMode::Dlt645 => "Read-only meter service. Local value generation is available; clients read values explicitly. No remote writes or push notifications.",
        IndustrialMode::SiemensS7 => "Experimental static service. Access metadata is not a verified remote-write ACL; live generation is unavailable pending unmodified upstream support.",
        IndustrialMode::EthernetIp => "Experimental static service. Access metadata is not a verified remote-write ACL; live generation and NOP keep-alives are unsupported. Idle clients may need explicit reconnect; never replay an uncertain write automatically.",
    }
}
