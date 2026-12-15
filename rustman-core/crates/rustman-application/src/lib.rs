//! Headless use-case policy. Hosts provide transport, scheduling, and persistence.

pub mod authentication;
pub mod catalog;
pub mod catalog_search;
pub mod coap;
pub mod nats;
pub mod redis;
pub mod diagnostics;
pub mod desktop;
pub mod desktop_workspace;
pub mod documents;
pub mod environment;
pub mod table_exchange;
pub mod response_comparison;
pub mod response_captures;
pub mod json_inspection;
pub mod execution;
pub mod export;
pub mod history;
pub mod http_execution;
pub mod http_session;
pub mod import;
pub mod installation;
pub mod migration;
pub mod preparation;
pub mod records;
pub mod requests;
pub mod scripting;
pub mod sessions;
pub mod simulators;
pub mod startup;
pub mod workspace;
pub use rustman_domain as domain;
pub use rustman_protocol_api as protocol;
pub use rustman_script_api as script;
pub use rustman_simulator_api as simulator;

pub mod input_rows;
pub mod sockets;
pub mod payloads;
pub mod mqtt;
pub mod stream_preparation;
pub mod network_settings;
pub mod exchange;
pub mod runner;

pub mod tls;
pub mod http_security;

pub mod grpc;

pub mod workflow_bundle;
pub mod workspace_backup;

pub mod workspace_validation;
pub mod workspace_inspection;
pub mod workspace_selection;

pub mod serial;

pub mod payload_examples;
pub mod notes;

pub mod stream_view;
pub mod http_defaults;
pub mod response_variables;

pub mod schema_authoring;

pub mod captured_payload;

pub mod websocket_payload;
