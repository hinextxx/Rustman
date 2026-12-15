mod runtime;
pub(crate) mod navigation;
pub(crate) mod service_address;
pub(crate) mod dlt645;
pub(crate) mod snmp;
pub(crate) mod snmp_service;
pub(crate) mod snmp_receiver;
pub(crate) mod snmp_sender;
pub(crate) mod definition_exchange;

pub use runtime::{
    display_data_value, parse_register_values, spawn_industrial_runtime, IndustrialCommand,
    IndustrialEvent, IndustrialOwner, IndustrialRuntimeHandle,
};

pub(crate) mod client_exchange;
pub(crate) mod monitor_exchange;
pub(crate) mod acquired_values;

mod spreadsheet;
