//! Development-only loopback OAuth fixture, never a production identity provider.
use crate::{process::ServerProcess, telemetry::Telemetry};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Form, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use oauth2::{PkceCodeChallenge, PkceCodeVerifier};
use rustman_simulator_api::{
    OAuthConsent, OAuthServerConfig, SimulatorEndpoint, SimulatorError, TrafficDirection,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};
use uuid::Uuid;

#[derive(Default)]
struct Store {
    codes: HashMap<String, Code>,
    access: HashMap<String, Instant>,
    refresh: HashMap<String, (String, Instant)>,
}
struct Code {
    client: String,
    redirect: String,
    challenge: String,
    expires: Instant,
}
#[derive(Clone)]
struct Fixture {
    store: Arc<Mutex<Store>>,
    config: Arc<OAuthServerConfig>,
}

pub(crate) async fn spawn(
    bind: std::net::SocketAddr,
    config: OAuthServerConfig,
    cancellation: CancellationToken,
    telemetry: Telemetry,
) -> Result<ServerProcess, SimulatorError> {
    config.validate()?;
    if !bind.ip().is_loopback() {
        return Err(SimulatorError::InvalidConfiguration(
            "OAuth development fixtures only support loopback addresses".into(),
        ));
    }
    let tls = match &config.tls { Some(files) => Some(crate::http_tls::config(files).await?), None => None };
    let secure = tls.is_some();
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .map_err(|e| SimulatorError::Bind(e.to_string()))?;
    let address = listener
        .local_addr()
        .map_err(|e| SimulatorError::Bind(e.to_string()))?;
    let (router, store) = router(config, cancellation.clone(), telemetry);
    let shutdown = cancellation.clone();
    let task = tokio::spawn(async move {
        if let Some(tls) = tls {
            crate::http_tls::serve(listener, router, tls, shutdown).await
        } else {
            axum::serve(listener, router)
                .with_graceful_shutdown(shutdown.cancelled_owned())
                .await
                .map_err(|e| SimulatorError::Runtime(e.to_string()))
        }
    });
    let endpoints = [
        ("Base URL", ""),
        ("Authorization", "/authorize"),
        ("Token", "/token"),
        ("Protected resource", "/resource"),
        ("API key resource", "/api-key"),
        ("GraphQL endpoint", "/graphql"),
        ("Event stream", "/sse/events"),
        ("Protected WebSocket", "/ws/echo"),
    ]
    .into_iter()
    .map(|(name, path)| SimulatorEndpoint {
        name: name.into(),
        uri: format!("{}://{address}{path}", match (secure, path.starts_with("/ws/")) {
            (true, true) => "wss", (false, true) => "ws", (true, false) => "https", (false, false) => "http",
        }),
    })
    .collect();
    Ok(
        ServerProcess::task(address, endpoints, task, cancellation).with_reset(move || {
            *store
                .lock()
                .map_err(|_| SimulatorError::Runtime("OAuth fixture state unavailable".into()))? =
                Store::default();
            Ok(())
        }),
    )
}

fn router(
    config: OAuthServerConfig,
    cancellation: CancellationToken,
    telemetry: Telemetry,
) -> (Router, Arc<Mutex<Store>>) {
    let fixture = Fixture {
        store: Arc::new(Mutex::new(Store::default())),
        config: Arc::new(config),
    };
    let store = fixture.store.clone();
    let protected = Router::new()
        .merge(crate::graphql::streaming_router(cancellation.clone(), telemetry.clone(), fixture.config.subscription_tenant.clone()))
        .merge(crate::websocket::router(Default::default(), cancellation.clone(), telemetry.clone()))
        .merge(crate::sse::router(
            Default::default(),
            cancellation,
            telemetry.clone(),
        ))
        .layer(axum::middleware::from_fn_with_state(
            fixture.clone(),
            protect,
        ));
    let router = Router::new()
        .route("/authorize", get(authorize))
        .route("/token", post(token))
        .route("/resource", get(resource))
        .route("/api-key", get(api_key))
        .with_state(fixture)
        .merge(protected)
        .layer(DefaultBodyLimit::max(16 * 1024))
        .layer(axum::middleware::from_fn(
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let telemetry = telemetry.clone();
                async move {
                    // Only fixed route labels are logged; never query strings, headers or bodies.
                    let path = match request.uri().path() {
                        "/authorize" => "authorize",
                        "/token" => "token",
                        "/resource" => "resource",
                        "/api-key" => "api-key",
                        "/graphql" => "graphql",
                        "/sse/events" => "events",
                        "/ws/echo" => "websocket echo",
                        "/ws/push" => "websocket push",
                        "/health" => "health",
                        _ => "unknown route",
                    };
                    telemetry.record(
                        TrafficDirection::ClientToServer,
                        format!("OAuth fixture {path}"),
                    );
                    let response = next.run(request).await;
                    telemetry.record(
                        TrafficDirection::ServerToClient,
                        format!("OAuth fixture {path}: HTTP {}", response.status().as_u16()),
                    );
                    response
                }
            },
        ));
    (router, store)
}

async fn protect(
    State(fixture): State<Fixture>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let pairs: HashMap<String, String> =
        url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect();
    let access = request
        .headers()
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let valid = fixture.store.lock().is_ok_and(|mut store| {
        prune(&mut store);
        access.is_some_and(|a| store.access.contains_key(a))
    });
    if request.uri().path() == "/health"
        || valid
        || valid_api_key(&fixture, request.headers(), &pairs)
    {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"invalid_token"})),
        )
            .into_response()
    }
}
pub struct OAuthFixture {
    pub base_url: String,
    stop: CancellationToken,
    task: AbortOnDropHandle<std::io::Result<()>>,
}
impl OAuthFixture {
    pub async fn start(port: u16) -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
        let base_url = format!("http://{}", listener.local_addr()?);
        let stop = CancellationToken::new();
        let (events, _) = tokio::sync::broadcast::channel(16);
        let telemetry = Telemetry::new(
            rustman_simulator_api::SimulatorId::new("standalone-oauth").expect("static ID"),
            events,
        );
        let (router, _) = router(OAuthServerConfig::default(), stop.clone(), telemetry);
        let shutdown = stop.clone();
        let task = AbortOnDropHandle::new(tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(shutdown.cancelled_owned())
                .await
        }));
        Ok(Self {
            base_url,
            stop,
            task,
        })
    }
    pub async fn shutdown(mut self) {
        self.stop.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(2), &mut self.task).await;
    }
}
impl Drop for OAuthFixture {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

#[derive(Deserialize)]
struct Authorize {
    client_id: String,
    redirect_uri: String,
    response_type: String,
    state: String,
    code_challenge: String,
    code_challenge_method: String,
    #[serde(default)]
    decision: String,
    #[serde(default)]
    scope: String,
}
fn invalid() -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error":"invalid_grant"})),
    )
        .into_response()
}
fn redirect_allowed(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|u| {
        u.scheme() == "http"
            && u.host_str() == Some("127.0.0.1")
            && u.port().is_some()
            && u.path() == "/oauth/callback"
            && u.query().is_none()
            && u.fragment().is_none()
            && u.username().is_empty()
            && u.password().is_none()
    })
}
fn prune(store: &mut Store) {
    let now = Instant::now();
    store.codes.retain(|_, c| c.expires > now);
    store.access.retain(|_, t| *t > now);
    store.refresh.retain(|_, (_, t)| *t > now);
}
async fn authorize(State(fixture): State<Fixture>, Query(mut a): Query<Authorize>) -> Response {
    if a.client_id != fixture.config.public_client_id
        || !redirect_allowed(&a.redirect_uri)
        || a.response_type != "code"
        || a.code_challenge_method != "S256"
        || a.code_challenge.len() != 43
        || a.state.is_empty()
        || a.state.len() > 128
        || a.scope.len() > 1024
    {
        return invalid();
    }
    match fixture.config.consent {
        OAuthConsent::Prompt => {}
        OAuthConsent::Allow => a.decision = "allow".into(),
        OAuthConsent::Deny => a.decision = "deny".into(),
    }
    if a.decision.is_empty() {
        let mut accept = url::Url::parse("http://127.0.0.1/authorize").expect("static URL");
        accept.query_pairs_mut().extend_pairs([
            ("client_id", a.client_id.as_str()),
            ("redirect_uri", &a.redirect_uri),
            ("response_type", &a.response_type),
            ("state", &a.state),
            ("code_challenge", &a.code_challenge),
            ("code_challenge_method", &a.code_challenge_method),
            ("scope", &a.scope),
        ]);
        let query = accept.query().unwrap_or_default().replace('&', "&amp;");
        return Html(format!("<!doctype html><html><head><title>Rustman local OAuth fixture</title></head><body><h1>Local development authorization</h1><p>This is a test fixture, not a real account or identity provider.</p><p><a href=\"/authorize?{query}&amp;decision=allow\">Allow Rustman</a></p><p><a href=\"/authorize?{query}&amp;decision=deny\">Deny</a></p></body></html>")).into_response();
    }
    let mut redirect = url::Url::parse(&a.redirect_uri).expect("validated redirect");
    redirect.query_pairs_mut().append_pair("state", &a.state);
    match a.decision.as_str() {
        "allow" => {
            let Ok(mut store) = fixture.store.lock() else {
                return invalid();
            };
            prune(&mut store);
            if store.codes.len() >= 128 {
                return invalid();
            }
            let code = Uuid::new_v4().to_string();
            store.codes.insert(
                code.clone(),
                Code {
                    client: a.client_id,
                    redirect: a.redirect_uri,
                    challenge: a.code_challenge,
                    expires: Instant::now() + Duration::from_secs(fixture.config.code_ttl_seconds),
                },
            );
            redirect.query_pairs_mut().append_pair("code", &code);
        }
        "deny" => {
            redirect
                .query_pairs_mut()
                .append_pair("error", "access_denied");
        }
        _ => return invalid(),
    }
    axum::response::Redirect::to(redirect.as_str()).into_response()
}

async fn token(
    State(fixture): State<Fixture>,
    headers: HeaderMap,
    Form(values): Form<HashMap<String, String>>,
) -> Response {
    let field = |key: &str| values.get(key).map(String::as_str).unwrap_or_default();
    if values.len() > 16 || values.values().any(|v| v.len() > 4096) {
        return invalid();
    }
    let expected = format!(
        "Basic {}",
        STANDARD.encode(format!(
            "{}:{}",
            url::form_urlencoded::byte_serialize(fixture.config.client_id.as_bytes())
                .collect::<String>(),
            url::form_urlencoded::byte_serialize(fixture.config.client_secret.as_bytes())
                .collect::<String>()
        ))
    );
    let basic =
        headers.get("authorization").and_then(|h| h.to_str().ok()) == Some(expected.as_str());
    let cc = basic
        || (field("client_id") == fixture.config.client_id
            && field("client_secret") == fixture.config.client_secret);
    let client = if basic {
        fixture.config.client_id.as_str()
    } else {
        field("client_id")
    };
    let Ok(mut store) = fixture.store.lock() else {
        return invalid();
    };
    prune(&mut store);
    if store.access.len() >= 128 || store.refresh.len() >= 128 {
        return invalid();
    }
    let issue_refresh = match field("grant_type") {
        "client_credentials" if cc => false,
        "authorization_code" if client == fixture.config.public_client_id => {
            let Some(code) = store.codes.remove(field("code")) else {
                return invalid();
            };
            let verifier = field("code_verifier");
            if !(43..=128).contains(&verifier.len())
                || !verifier
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
                || code.client != client
                || code.redirect != field("redirect_uri")
            {
                return invalid();
            }
            let challenge = PkceCodeChallenge::from_code_verifier_sha256(&PkceCodeVerifier::new(
                verifier.to_string(),
            ));
            if challenge.as_str() != code.challenge {
                return invalid();
            }
            true
        }
        "refresh_token" if client == fixture.config.public_client_id => {
            let Some((owner, _)) = store.refresh.remove(field("refresh_token")) else {
                return invalid();
            };
            if owner != client {
                return invalid();
            }
            true
        }
        _ => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error":"invalid_client"})),
            )
                .into_response();
        }
    };
    let access = Uuid::new_v4().to_string();
    store.access.insert(
        access.clone(),
        Instant::now() + Duration::from_secs(fixture.config.access_ttl_seconds),
    );
    let mut response = json!({"access_token":access,"token_type":"Bearer","expires_in":fixture.config.access_ttl_seconds});
    if issue_refresh {
        let refresh = Uuid::new_v4().to_string();
        store.refresh.insert(
            refresh.clone(),
            (
                client.to_string(),
                Instant::now() + Duration::from_secs(fixture.config.refresh_ttl_seconds),
            ),
        );
        response["refresh_token"] = json!(refresh);
    }
    ([("Cache-Control", "no-store")], Json(response)).into_response()
}
async fn resource(State(fixture): State<Fixture>, headers: HeaderMap) -> Response {
    let access = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let Ok(mut store) = fixture.store.lock() else {
        return invalid();
    };
    prune(&mut store);
    if access.is_some_and(|a| store.access.contains_key(a)) {
        Json(json!({"authorized":true,"service":"Rustman local OAuth fixture"})).into_response()
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"invalid_token"})),
        )
            .into_response()
    }
}

fn valid_api_key(fixture: &Fixture, headers: &HeaderMap, query: &HashMap<String, String>) -> bool {
    headers.get("x-api-key").and_then(|v| v.to_str().ok()) == Some(fixture.config.api_key.as_str())
        || query
            .get("api_key")
            .is_some_and(|v| v == &fixture.config.api_key)
}

async fn api_key(
    State(fixture): State<Fixture>,
    headers: HeaderMap,
    Query(values): Query<HashMap<String, String>>,
) -> Response {
    if valid_api_key(&fixture, &headers, &values) {
        Json(json!({"authorized":true,"authentication":"API Key"})).into_response()
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"invalid_api_key"})),
        )
            .into_response()
    }
}
