use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, get};
use axum::Json;
use axum::Router;
use rustman_simulator_api::{
    HttpRouteConfig, HttpRouteMethod, HttpServerConfig, SimulatorEndpoint, SimulatorError,
    TrafficDirection,
};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::process::ServerProcess;
use crate::telemetry::Telemetry;

const MAX_DELAY_MS: u64 = 30_000;

#[derive(Clone)]
struct HttpState {
    telemetry: Telemetry,
    cancellation: CancellationToken,
}

#[derive(Default)]
struct RouteCursor { next: usize, hits: u64 }
struct RouteRun { epoch: u64, cursors: Vec<RouteCursor> }
struct Admission { index: usize, epoch: u64, hit: u64, position: usize, total: usize,
    status: u16, headers: Vec<rustman_simulator_api::HttpHeaderConfig>, body: String, delay_ms: u64 }

pub(crate) async fn spawn(
    bind: SocketAddr,
    config: HttpServerConfig,
    cancellation: CancellationToken,
    telemetry: Telemetry,
) -> Result<ServerProcess, SimulatorError> {
    config.validate()?;
    validate_headers(&config)?;
    let tls = match &config.tls {
        Some(files) => Some(crate::http_tls::config(files).await?),
        None => None,
    };
    let secure = tls.is_some();
    let listener = TcpListener::bind(bind)
        .await
        .map_err(|error| SimulatorError::Bind(error.to_string()))?;
    let bound_address = listener
        .local_addr()
        .map_err(|error| SimulatorError::Bind(error.to_string()))?;
    let state = HttpState {
        telemetry: telemetry.clone(),
        cancellation: cancellation.clone(),
    };
    let mut router = Router::new()
        .route("/health", get(health))
        .route("/echo", any(echo))
        .route("/status/{code}", any(status))
        .route("/delay/{milliseconds}", any(delay))
        .route("/redirect", any(redirect))
        .route("/auth/basic", any(basic_auth))
        .route("/auth/bearer", any(bearer_auth))
        .route("/cookies", any(cookies))
        .route("/cookies/set/{value}", any(set_cookie))
        .route("/binary", any(binary)).fallback(no_route);
    let run = std::sync::Arc::new(std::sync::Mutex::new(RouteRun {epoch:0,cursors:(0..config.routes.len()).map(|_|RouteCursor::default()).collect()}));
    let mut configured_routes: HashMap<String, Vec<(usize,HttpRouteConfig)>> = HashMap::new();
    for (index,route) in config.routes.iter().enumerate().filter(|(_,route)| route.enabled) {
        configured_routes
            .entry(route.path.clone())
            .or_default()
            .push((index,route.clone()));
    }
    for (path, routes) in configured_routes {
        let explicit_head = routes.iter().any(|(_,r)| r.method == HttpRouteMethod::Head);
        let route_telemetry = telemetry.clone();
        let cancel = cancellation.clone(); let run = run.clone();
        router = router.route(&path, any(move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            // One admission lock advances a cursor before delay; Reset uses the same lock.
            let selected = {
                let mut state = run.lock().unwrap_or_else(|e|e.into_inner());
                let epoch = state.epoch;
                let mut exhausted = 0_usize;
                let selected = routes.iter().find_map(|(index,route)| {
                    if !(route.method == HttpRouteMethod::Any || route.method.label() == method.as_str()
                        || (!explicit_head && method == Method::HEAD && route.method == HttpRouteMethod::Get))
                        || !conditions_match(&route.response.conditions,&uri,&headers) {return None;}
                    let cursor=&mut state.cursors[*index]; let response=&route.response;
                    let total=response.sequence.len();
                    if total>0 && cursor.next>=total && response.exhaustion==rustman_simulator_api::HttpSequenceExhaustion::StopMatching {exhausted += 1; return None;}
                    let position=if total==0 {0}else{cursor.next.min(total-1)};
                    let (status,body,delay_ms)=response.sequence.get(position).map_or((response.status,&response.body,response.delay_ms),|step|(step.status,&step.body,step.delay_ms));
                    cursor.hits=cursor.hits.saturating_add(1); cursor.next=cursor.next.saturating_add(1).min(total);
                    Some(Admission{index:*index,epoch,hit:cursor.hits,position:position+1,total:total.max(1),status,body:body.clone(),headers:response.headers.clone(),delay_ms})
                });
                (selected, exhausted)
            };
            let telemetry = route_telemetry.clone(); let cancel = cancel.clone();
            async move {
                match selected {
                    (Some(reply), _) => configured_response(reply, telemetry, method, uri, body, cancel).await,
                    (None, exhausted) => {
                        telemetry.record(TrafficDirection::ClientToServer,
                            format!("{method}: no configured candidate accepted; {exhausted} matching sequences exhausted"));
                        telemetry.record(TrafficDirection::ServerToClient, "404 prepared; no route matched method/conditions or all matching sequences exhausted");
                        StatusCode::NOT_FOUND.into_response()
                    }
                }
            }
        }));
    }
    let inspector = telemetry.http_inspector.clone();
    let router = router.with_state(state).layer(axum::middleware::from_fn(move |request: axum::extract::Request, next: axum::middleware::Next| {
        crate::http_inspection::observe(inspector.clone(), request, next)
    }));
    let task_cancellation = cancellation.clone();
    let task = tokio::spawn(async move {
        if let Some(tls) = tls {
            crate::http_tls::serve(listener, router, tls, task_cancellation).await
        } else {
            axum::serve(listener, router)
                .with_graceful_shutdown(task_cancellation.cancelled_owned())
                .await
                .map_err(|error| SimulatorError::Runtime(error.to_string()))
        }
    });
    let scheme = if secure { "https" } else { "http" };
    let base = format!("{scheme}://{bound_address}");
    let mut endpoints = vec![
        SimulatorEndpoint {
            name: "Base URL".into(),
            uri: base.clone(),
        },
        SimulatorEndpoint {
            name: "Echo".into(),
            uri: format!("{base}/echo"),
        },
    ];
    endpoints.extend(
        config
            .routes
            .into_iter()
            .filter(|route| route.enabled)
            .map(|route| SimulatorEndpoint {
                name: route.name,
                uri: format!("{base}{}", route.path),
            }),
    );
    Ok(ServerProcess::task(
        bound_address,
        endpoints,
        task,
        cancellation,
    ).with_reset(move || {
        let mut state=run.lock().unwrap_or_else(|e|e.into_inner());
        state.epoch=state.epoch.saturating_add(1);
        state.cursors.iter_mut().for_each(|c|*c=RouteCursor::default());
        Ok(())
    }))
}

fn conditions_match(conditions: &rustman_simulator_api::HttpConditions, uri: &Uri, headers: &HeaderMap) -> bool {
    let query = uri.query().unwrap_or_default();
    if query.len() > 8192 { return false; }
    let values = url::form_urlencoded::parse(query.as_bytes()).collect::<Vec<_>>();
    conditions.query.iter().filter(|r| r.enabled).all(|r| {
        let mut found = values.iter().filter(|(name, _)| name == &r.name);
        found.next().is_some_and(|(_, value)| value == &r.value) && found.next().is_none()
    }) && conditions.headers.iter().filter(|r| r.enabled).all(|r| {
        let mut found = headers.get_all(r.name.as_str()).iter();
        found.next().is_some_and(|value| value.as_bytes() == r.value.as_bytes()) && found.next().is_none()
    })
}

fn validate_headers(config: &HttpServerConfig) -> Result<(), SimulatorError> {
    for route in config.routes.iter().filter(|route| route.enabled) {
        for predicate in route.response.conditions.headers.iter().filter(|r| r.enabled) {
            HeaderName::from_bytes(predicate.name.as_bytes()).map_err(|_| SimulatorError::InvalidConfiguration("Invalid HTTP condition header name".into()))?;
            HeaderValue::from_str(&predicate.value).map_err(|_| SimulatorError::InvalidConfiguration("Invalid HTTP condition header value".into()))?;
        }
        for response_header in route
            .response
            .headers
            .iter()
            .filter(|header| header.enabled)
        {
            HeaderName::from_bytes(response_header.name.as_bytes()).map_err(|error| {
                SimulatorError::InvalidConfiguration(format!(
                    "Invalid response header name '{}' in route '{}': {error}",
                    response_header.name, route.name
                ))
            })?;
            HeaderValue::from_str(&response_header.value).map_err(|error| {
                SimulatorError::InvalidConfiguration(format!(
                    "Invalid response header value for '{}' in route '{}': {error}",
                    response_header.name, route.name
                ))
            })?;
        }
    }
    Ok(())
}

async fn configured_response(
    reply: Admission,
    telemetry: Telemetry,
    method: Method,
    uri: Uri,
    body: Bytes,
    cancellation: CancellationToken,
) -> Response {
    telemetry.record(
        TrafficDirection::ClientToServer,
        format!(
            "{method} {} ({} bytes) -> route {} / epoch {} / hit {} / response {} of {}",
            uri.path(), body.len(), reply.index+1, reply.epoch, reply.hit, reply.position, reply.total
        ),
    );
    if reply.delay_ms > 0 {
        tokio::select! { biased;
            () = cancellation.cancelled() => {
                telemetry.record(TrafficDirection::System, format!("Route {} / epoch {} / hit {} canceled during delay; client receipt unobserved",reply.index+1,reply.epoch,reply.hit));
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            },
            () = tokio::time::sleep(Duration::from_millis(reply.delay_ms)) => {}
        }
    }
    let status =
        StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = (status, if method == Method::HEAD { String::new() } else { reply.body }).into_response();
    let mut configured_names = HashSet::new();
    for response_header in reply
        .headers
        .into_iter()
        .filter(|header| header.enabled)
    {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(response_header.name.as_bytes()),
            HeaderValue::from_str(&response_header.value),
        ) {
            if configured_names.insert(name.clone()) {
                response.headers_mut().remove(&name);
            }
            response.headers_mut().append(name, value);
        }
    }
    telemetry.record(
        TrafficDirection::ServerToClient,
        format!("{} response prepared from route {} / epoch {} / hit {}; client receipt unobserved", status.as_u16(), reply.index+1, reply.epoch, reply.hit),
    );
    response
}

async fn no_route(State(state): State<HttpState>, method: Method) -> Response {
    state.telemetry.record(TrafficDirection::ClientToServer, format!("{method}: no enabled route for this path"));
    state.telemetry.record(TrafficDirection::ServerToClient, "404 fallback prepared; client receipt unobserved");
    StatusCode::NOT_FOUND.into_response()
}

async fn health(State(state): State<HttpState>) -> Response {
    state
        .telemetry
        .record(TrafficDirection::ClientToServer, "GET /health");
    state
        .telemetry
        .record(TrafficDirection::ServerToClient, "200 health response");
    Json(json!({ "status": "ready" })).into_response()
}

async fn echo(
    State(state): State<HttpState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    state.telemetry.record(
        TrafficDirection::ClientToServer,
        format!("{method} {} ({} bytes)", uri.path(), body.len()),
    );
    let headers: BTreeMap<_, _> = headers
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_string(),
                value.to_str().unwrap_or("<binary>").to_string(),
            )
        })
        .collect();
    state
        .telemetry
        .record(TrafficDirection::ServerToClient, "200 echo response");
    Json(json!({
        "method": method.as_str(),
        "path": uri.path(),
        "query": uri.query(),
        "headers": headers,
        "body": String::from_utf8_lossy(&body),
        "body_bytes": body.len(),
    }))
    .into_response()
}

async fn status(State(state): State<HttpState>, Path(code): Path<u16>) -> Response {
    let status = StatusCode::from_u16(code).unwrap_or(StatusCode::BAD_REQUEST);
    state.telemetry.record(
        TrafficDirection::ClientToServer,
        format!("status scenario requested {code}"),
    );
    state.telemetry.record(
        TrafficDirection::ServerToClient,
        format!("{} status response", status.as_u16()),
    );
    (status, Json(json!({ "status": status.as_u16() }))).into_response()
}

async fn delay(State(state): State<HttpState>, Path(milliseconds): Path<u64>) -> Response {
    if milliseconds > MAX_DELAY_MS {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Delay cannot exceed 30000 ms" })),
        )
            .into_response();
    }
    state.telemetry.record(
        TrafficDirection::ClientToServer,
        format!("delay scenario requested {milliseconds} ms"),
    );
    tokio::select! {biased; ()=state.cancellation.cancelled()=>return StatusCode::SERVICE_UNAVAILABLE.into_response(), ()=tokio::time::sleep(Duration::from_millis(milliseconds))=>{}}
    state
        .telemetry
        .record(TrafficDirection::ServerToClient, "200 delayed response");
    Json(json!({ "delayed_ms": milliseconds })).into_response()
}

async fn redirect(State(state): State<HttpState>) -> Redirect {
    state
        .telemetry
        .record(TrafficDirection::ServerToClient, "307 redirect to /echo");
    Redirect::temporary("/echo")
}

async fn basic_auth(State(state): State<HttpState>, headers: HeaderMap) -> Response {
    authorize(
        &state,
        &headers,
        "Basic dXNlcjpwYXNz",
        "Basic realm=\"Rustman\"",
    )
}

async fn bearer_auth(State(state): State<HttpState>, headers: HeaderMap) -> Response {
    authorize(&state, &headers, "Bearer rustman", "Bearer")
}

fn authorize(state: &HttpState, headers: &HeaderMap, expected: &str, challenge: &str) -> Response {
    let authorized = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        == Some(expected);
    state.telemetry.record(
        TrafficDirection::ClientToServer,
        if authorized {
            "accepted authorization"
        } else {
            "rejected authorization"
        },
    );
    if authorized {
        return Json(json!({ "authenticated": true })).into_response();
    }
    let mut response = (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "authenticated": false })),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(challenge) {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, value);
    }
    response
}

async fn cookies(State(state): State<HttpState>, headers: HeaderMap) -> Response {
    let cookie = headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    state.telemetry.record(
        TrafficDirection::ClientToServer,
        format!("cookie request ({} bytes)", cookie.len()),
    );
    Json(json!({ "cookie": cookie })).into_response()
}

async fn set_cookie(State(state): State<HttpState>, Path(value): Path<String>) -> Response {
    let mut response = Json(json!({ "cookie": value })).into_response();
    let cookie = format!("rustman={value}; Path=/; HttpOnly; SameSite=Lax");
    match HeaderValue::from_str(&cookie) {
        Ok(value) => {
            response.headers_mut().insert(header::SET_COOKIE, value);
            state
                .telemetry
                .record(TrafficDirection::ServerToClient, "set rustman cookie");
            response
        }
        Err(_) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Cookie value is invalid" })),
        )
            .into_response(),
    }
}

async fn binary(State(state): State<HttpState>) -> Response {
    const PAYLOAD: &[u8] = b"\x00Rustman\xff\x10";
    state.telemetry.record(
        TrafficDirection::ServerToClient,
        format!("200 binary response ({} bytes)", PAYLOAD.len()),
    );
    (
        [(header::CONTENT_TYPE, "application/octet-stream")],
        PAYLOAD,
    )
        .into_response()
}
