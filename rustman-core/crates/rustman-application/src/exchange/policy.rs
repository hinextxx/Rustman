use rustman_domain::request::*;

pub(crate) fn exclude_credentials(definition: &mut RequestDefinition) {
    for row in &mut definition.variables {
        row.value.clear();
        row.enabled = false;
    }
    match &mut definition.protocol {
        ProtocolDefinition::Grpc(grpc) => headers(&mut grpc.metadata),
        ProtocolDefinition::Nats(nats) => headers(&mut nats.headers),
        ProtocolDefinition::Http(http) => {
            if !matches!(
                http.auth,
                Authorization::ApiKey(_) | Authorization::OAuth(_)
            ) {
                http.auth = Authorization::None;
            }
            headers(&mut http.headers);
        }
        ProtocolDefinition::Websocket(ws) => {
            ws.auth = Authorization::None;
            headers(&mut ws.headers);
        }
        ProtocolDefinition::Graphql(graphql) => {
            graphql.connection_init.clear();
            auth(&mut graphql.auth);
            headers(&mut graphql.headers);
        }
        ProtocolDefinition::Sse(sse) => {
            auth(&mut sse.options.auth);
            headers(&mut sse.options.headers);
        }
        ProtocolDefinition::SocketIo(socket) => {
            socket.namespace_auth.clear();
            socket.auth_token = SecretInput::Unavailable;
        }
        ProtocolDefinition::Mqtt(mqtt) => {
            let anonymous = mqtt.username.is_empty() && mqtt.password.value() == Some("");
            mqtt.username.clear();
            mqtt.password = if anonymous { SecretInput::default() } else { SecretInput::Unavailable };
        }
        ProtocolDefinition::Redis(redis) => {
            if let Some(security) = &mut redis.security {
                security.invalidate_local_references();
            }
        }
        ProtocolDefinition::Tcp(_) | ProtocolDefinition::Udp(_) | ProtocolDefinition::Coap(_) | ProtocolDefinition::Serial(_) | ProtocolDefinition::Industrial(_) => {}
    }
}

fn auth(value: &mut HeaderAuthorization) {
    value.username.clear();
    value.password = SecretInput::Unavailable;
    value.token = SecretInput::Unavailable;
}

fn headers(rows: &mut [InputRow]) {
    for row in rows {
        if matches!(
            row.key.trim().to_ascii_lowercase().as_str(),
            "authorization" | "proxy-authorization" | "cookie" | "x-api-key" | "api-key"
        ) {
            row.value.clear();
            row.enabled = false;
        }
    }
}
