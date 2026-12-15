use super::*;
use gpui_kit::component::{
    menu::{DropdownMenu, PopupMenuItem},
    Disableable,
};

struct Field {
    key: &'static str,
    label: &'static str,
    help: &'static str,
}

fn fields(kind: SimulatorKind) -> Vec<Field> {
    let mut rows = match kind {
        SimulatorKind::Coap => vec![("resources", "Resources (JSON)", "Array of path, payload, content_format and writable. Up to 32 unique relative paths and 64 KiB per payload.")],
        SimulatorKind::Grpc => vec![
            ("custom", "Custom typed service", "Edited through the descriptor service dialog."),
            ("required_authorization", "Test Authorization", "Optional exact Authorization value for calls and reflection; saved test value only."),
            ("delay_ms", "Response delay (ms)", "0-30000; applies before the response starts."),
            ("status_code", "Pre-response status", "0 proceeds; 1-16 fail before any response. Custom stream final status is configured in its response editor."),
            ("stream_count", "Watch message count", "1-100 server-streamed messages."),
            ("interval_ms", "Watch interval (ms)", "10-10000 milliseconds."),
            ("response_prefix", "Response prefix", "Prepended to each response text; at most 4096 bytes."),
            ("server_certificate", "Server certificate", "Optional PEM chain; enables TLS."),
            ("server_key", "Server private key", "PKCS#8 PEM path; required with certificate."),
            ("client_ca", "Client CA", "Optional PEM CA to require mutual TLS."),
        ],
        SimulatorKind::OAuth => vec![
            ("client_id", "Client ID", "Confidential development client; 1-128 unreserved ASCII characters."),
            ("client_secret", "Test client secret", "Saved with this local fixture profile. Never enter a production secret."),
            ("public_client_id", "Public PKCE client ID", "Native Authorization Code + S256 PKCE; must differ from Client ID."),
            ("api_key", "Test API key", "X-API-Key header or api_key query parameter; saved test value only."),
            ("access_ttl_seconds", "Access token lifetime (s)", "1-3600 seconds; acquire a new token after expiry."),
            ("code_ttl_seconds", "Authorization code lifetime (s)", "1-300 seconds; codes are single-use."),
            ("refresh_ttl_seconds", "Refresh token lifetime (s)", "1-86400 seconds; refresh tokens rotate on use."),
            ("consent", "Consent mode", "prompt shows Allow / Deny; allow and deny are deterministic test modes."),
            ("subscription_tenant", "Subscription tenant", "Optional: require this tenant in GraphQL connection_init JSON."),
            ("server_certificate", "Server certificate", "Optional PEM chain; enables HTTPS and WSS on the same listener."),
            ("server_key", "Server private key", "Unencrypted PKCS#8 PEM; requires a server certificate."),
            ("client_ca", "Client CA (optional)", "Require mTLS for all fixture endpoints, including the token endpoint."),
        ],
        SimulatorKind::Http => vec![
            ("server_certificate", "Server certificate", "PEM chain; empty certificate and key keep plain HTTP."),
            ("server_key", "Server private key", "Unencrypted PKCS#8 PEM; loopback HTTPS only."),
            ("client_ca", "Client CA (optional)", "Require client certificates signed by this CA."),
        ],
        SimulatorKind::Tcp | SimulatorKind::Udp => vec![
            ("response_mode", "Response action", "Echo, fixed bytes or consume without reply. TCP may close after its first read fragment; not message framing or a guaranteed RST."),
            ("response_hex", "Fixed response (Hex)", "Complete byte pairs, for example 6f 6b for ok; empty is allowed."),
            ("delay_ms", "Action delay (ms)", "0-30000 ms before the selected action. Stop interrupts the wait. UDP queues remain bounded by the operating system."),
            ("max_connections", "TCP connection limit", "1-128 concurrent TCP peers. Not used for connectionless UDP."),
        ],
        SimulatorKind::WebSocket => vec![
            (
                "message",
                "Push message",
                "Server push appends the sequence number. Echo remains unchanged.",
            ),
            (
                "count",
                "Push count",
                "1-100 messages per connection, then close.",
            ),
            (
                "interval_ms",
                "Push interval (ms)",
                "10-10000 ms between messages.",
            ),
        ],
        SimulatorKind::Sse => vec![
            ("required_authorization", "Required authorization", "Optional local fixture header, e.g. Bearer demo-token. Empty allows public streams."),
            (
                "event",
                "Event name",
                "Named events; match this name in the SSE client filter.",
            ),
            (
                "message",
                "Event message",
                "Each event appends its id and sequence.",
            ),
            (
                "count",
                "Event count",
                "1-100 events per stream; query parameters can override.",
            ),
            (
                "interval_ms",
                "Event interval (ms)",
                "10-10000 ms; interval_ms query parameter can override.",
            ),
        ],
        SimulatorKind::Graphql => vec![
            ("error_message", "Error field message", "The nullable error field returns this GraphQL error while unrelated data fields remain available. Up to 1024 bytes; no scripts."),
            ("tick_message", "Tick message prefix", "Subscription message prefix; sequence number is appended. Up to 1024 bytes."),
            (
                "default_name",
                "Greeting name",
                "Default name for hello when no argument is supplied.",
            ),
            (
                "initial_counter",
                "Initial counter",
                "Signed 32-bit value; Reset restores this value.",
            ),
            (
                "count",
                "Subscription tick count",
                "1-100 ticks by default; query arguments can override.",
            ),
            (
                "interval_ms",
                "Tick interval (ms)",
                "10-10000 ms by default; intervalMs can override.",
            ),
        ],
        SimulatorKind::SocketIo => vec![
            ("required_api_key", "Test handshake API key", "Optional X-API-Key header; saved fixture value, never a production credential."),
            ("namespace_token", "Test namespace token", "Require a separate namespace JSON token; blank disables this check."),
            ("server_certificate", "Server certificate", "PEM chain; enables HTTPS and WSS."),
            ("server_key", "Server private key", "Unencrypted PKCS#8 PEM."),
            ("client_ca", "Client CA (optional)", "Require client certificates signed by this CA."),
            (
                "namespace",
                "Namespace",
                "Root / is always available; optionally add a named namespace.",
            ),
            (
                "echo_event",
                "Echo event",
                "Payloads echo here and on message. Append .binary for a JSON byte-array response. Append .attachments to echo or ack events for (metadata, binary attachment array).",
            ),
            (
                "ack_event",
                "Acknowledgement event",
                "Acknowledges the received payload when the client requests an ack.",
            ),
        ],
        SimulatorKind::Mqtt => vec![
            ("transport", "Transport", "tcp or websocket; certificate files enable MQTTS or WSS."),
            ("username", "Test username", "Optional broker authentication; provide both username and password."),
            ("password", "Test password", "Saved fixture credential, never a production password."),
            ("server_certificate", "Server certificate", "PEM chain; enables TLS for the selected transport."),
            ("server_key", "Server private key", "Unencrypted PKCS#8 PEM."),
            ("client_ca", "Client CA (optional)", "Require client certificates signed by this CA."),
            (
                "max_connections",
                "Maximum connections",
                "1-1024 simultaneous clients; authentication is optional for this local fixture.",
            ),
            (
                "max_payload_bytes",
                "Maximum payload (bytes)",
                "1-4194304 bytes per MQTT payload.",
            ),
            (
                "max_inflight",
                "Maximum inflight messages",
                "1-1024 unacknowledged messages per client.",
            ),
        ],
    };
    if kind == SimulatorKind::Tcp {
        rows.extend([
            ("server_certificate", "Server certificate", "PEM chain; certificate and key enable TCP TLS without plaintext fallback."),
            ("server_key", "Server private key", "Unencrypted PKCS#8 PEM path; no HTTP ALPN is advertised."),
            ("client_ca", "Client CA (optional)", "Require client certificates signed by this CA. Configure client trust independently."),
        ]);
    }
    rows.into_iter()
        .filter(|(key, _, _)| kind != SimulatorKind::Udp || *key != "max_connections")
        .map(|(key, label, help)| Field { key, label, help })
        .collect()
}

pub(in crate::gui::views::app_view) fn default_fields(
    kind: SimulatorKind,
) -> HashMap<String, String> {
    let value = serde_json::to_value(SimulatorConfig::for_kind(kind))
        .expect("simulator configuration is serializable");
    fields(kind)
        .into_iter()
        .map(|field| {
            let value = &value["value"][field.key];
            let text = field_value_text(field.key, value);
            (field.key.to_string(), text)
        })
        .collect()
}

fn field_value_text(key: &str, value: &serde_json::Value) -> String {
    value.as_str().map(str::to_owned).unwrap_or_else(|| {
        if matches!(key, "required_authorization" | "server_certificate" | "server_key" | "client_ca") {
            String::new()
        } else {
            value.to_string()
        }
    })
}

fn tls_from_fields(values: &HashMap<String, String>) -> Result<Option<rustman_application::simulator::HttpServerTlsFiles>, String> {
    let value = |key: &str| values.get(key).map(|s| s.trim()).unwrap_or_default().to_string();
    let certificate_file = value("server_certificate");
    let private_key_file = value("server_key");
    let client_ca_file = value("client_ca");
    if certificate_file.is_empty() && private_key_file.is_empty() && client_ca_file.is_empty() { return Ok(None); }
    let tls = rustman_application::simulator::HttpServerTlsFiles {
        certificate_file, private_key_file, client_ca_file: (!client_ca_file.is_empty()).then_some(client_ca_file),
    };
    tls.validate().map_err(|e| e.user_message())?;
    Ok(Some(tls))
}

pub(super) fn fields_from_profile(profile: &SimulatorProfile) -> Result<HashMap<String, String>, String> {
    let serialized = serde_json::to_value(&profile.config).map_err(|error| error.to_string())?;
    let config = &serialized["value"];
    Ok(fields(profile.kind).into_iter().map(|field| {
        let value = match field.key {
            "server_certificate" => &config["tls"]["certificate_file"],
            "server_key" => &config["tls"]["private_key_file"],
            "client_ca" => &config["tls"]["client_ca_file"],
            _ => &config[field.key],
        };
        let text = field_value_text(field.key, value);
        (field.key.to_owned(), text)
    }).collect())
}

pub(super) fn config_from_fields(
    kind: SimulatorKind,
    values: &HashMap<String, String>,
) -> Result<SimulatorConfig, String> {
    if kind == SimulatorKind::Http {
        return Ok(SimulatorConfig::Http(HttpServerConfig { tls: tls_from_fields(values)?, routes: Vec::new() }));
    }
    let mut config =
        serde_json::to_value(SimulatorConfig::for_kind(kind)).map_err(|error| error.to_string())?;
    if matches!(kind, SimulatorKind::Grpc | SimulatorKind::OAuth | SimulatorKind::Mqtt | SimulatorKind::SocketIo | SimulatorKind::Tcp) {
        config["value"]["tls"] = serde_json::to_value(tls_from_fields(values)?).map_err(|e| e.to_string())?;
    }
    for field in fields(kind) {
        if matches!(field.key, "server_certificate" | "server_key" | "client_ca") { continue; }
        let Some(text) = values.get(field.key) else {
            continue;
        };
        let slot = &mut config["value"][field.key];
        *slot = if slot.is_string() || field.key == "required_authorization" {
            serde_json::Value::String(text.clone())
        } else if matches!(field.key, "resources" | "custom") {
            serde_json::from_str(text).map_err(|e| format!("Invalid {} JSON: {e}", field.label))?
        } else {
            let number = serde_json::from_str::<serde_json::Number>(text.trim())
                .map_err(|_| format!("{} must be a whole number", field.label))?;
            if !number.is_i64() && !number.is_u64() {
                return Err(format!("{} must be a whole number", field.label));
            }
            serde_json::Value::Number(number)
        };
    }
    let config = serde_json::from_value(config)
        .map_err(|error| format!("Invalid {} configuration: {error}", kind.label()))?;
    let mut profile = SimulatorProfile::loopback(kind);
    profile.config = config;
    profile.validate().map_err(|error| error.user_message())?;
    Ok(profile.config)
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn local_service_config_fields(
        &self,
        kind: SimulatorKind,
        cx: &App,
    ) -> HashMap<String, String> {
        self.local_services.config_inputs[&kind]
            .iter()
            .map(|(key, input)| (key.clone(), input.read(cx).value().to_string()))
            .collect()
    }

    pub(super) fn render_local_service_configuration(
        &self,
        kind: SimulatorKind,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let custom_grpc = kind == SimulatorKind::Grpc
            && serde_json::from_str::<Option<&serde_json::value::RawValue>>(
                &self.local_services.config_inputs[&kind]["custom"].read(cx).value(),
            ).ok().flatten().is_some();
        v_flex()
            .w_full()
            .flex_shrink_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_local_service_section_title(
                cx,
                "Protocol configuration",
                if kind == SimulatorKind::Mqtt {
                    "Experimental broker: forwarded QoS may exceed publish QoS. Not a QoS-conformance fixture. Stop before editing."
                } else if custom_grpc {
                    "Custom typed service active. Built-in Watch settings are retained but unused. Stop the service before editing."
                } else if kind == SimulatorKind::Graphql {
                    "Fixed schema: hello, counter, nullable error, setCounter and finite ticks. No arbitrary schema/resolver scripts. Stop before editing."
                } else {
                    "Settings are saved with this profile. Stop the service before editing."
                },
            ))
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .flex_wrap()
                    .gap(WORKSPACE_GAP)
                    .children(fields(kind).into_iter().filter(|field| field.key != "custom"
                        && !(custom_grpc && matches!(field.key, "stream_count" | "interval_ms" | "response_prefix"))).map(|field| {
                        if matches!(field.key, "response_mode" | "consent" | "transport") {
                            let choices: &[(&str, &str)] = match field.key {
                                "consent" => &[("prompt", "Prompt"), ("allow", "Allow"), ("deny", "Deny")],
                                "transport" => &[("tcp", "TCP"), ("websocket", "WebSocket")],
                                _ if kind == SimulatorKind::Tcp => &[("echo", "Echo"), ("fixed", "Fixed bytes"), ("no_response", "No response"), ("close_after_read", "Close after first read")],
                                _ => &[("echo", "Echo"), ("fixed", "Fixed bytes"), ("no_response", "No response")],
                            };
                            let input = self.local_services.config_inputs[&kind][field.key].clone();
                            let selected = input.read(cx).value().to_string();
                            let label = choices.iter().find(|(value, _)| *value == selected).map(|(_, label)| *label).unwrap_or("Invalid action");
                            return v_flex()
                                .flex_grow(1.)
                                .flex_basis(px(240.))
                                .min_w(px(240.))
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(field.label),
                                )
                                .child(
                                    Button::new((
                                        "socket-service-response-mode",
                                        local_service_index(kind),
                                    ))
                                    .with_size(FORM_CONTROL_SIZE)
                                    .w_full()
                                    .label(label)
                                    .disabled(disabled)
                                    .icon(IconName::ChevronDown)
                                    .dropdown_menu_with_anchor(
                                        Anchor::TopLeft,
                                        workspace_menu(
                                            self.focus_handle.clone(),
                                            move |mut menu, _, _| {
                                                for &(mode, label) in choices {
                                                    let input = input.clone();
                                                    menu = menu.item(
                                                        PopupMenuItem::new(label).on_click(
                                                            move |_, window, cx| {
                                                                input.update(cx, |state, cx| {
                                                                    state
                                                                        .set_value(mode, window, cx)
                                                                });
                                                            },
                                                        ),
                                                    );
                                                }
                                                menu
                                            },
                                        ),
                                    ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .w_full()
                                        .whitespace_normal()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(field.help),
                                )
                                .into_any_element();
                        }
                        div()
                            .flex_grow(1.)
                            .flex_basis(px(240.))
                            .min_w(px(240.))
                            .child(self.render_local_service_input(
                                cx,
                                field.label,
                                field.help,
                                &self.local_services.config_inputs[&kind][field.key],
                                disabled || (field.key == "response_hex" && self.local_services.config_inputs[&kind]["response_mode"].read(cx).value().as_ref() != "fixed"),
                            ))
                            .into_any_element()
                    })),
            )
    }
}
