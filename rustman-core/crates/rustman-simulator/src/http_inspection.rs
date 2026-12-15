//! Transparent request observation. It neither consumes nor advances route state.
use axum::{body::Body, extract::Request, middleware::Next, response::Response};
use http_body_util::BodyExt;
use rustman_simulator_api::{HttpInspectionAction, HttpInspectionSnapshot, HttpRequestObservation};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Semaphore;

const ROWS: usize = 64;
const BYTES: usize = 512 * 1024;
const PREFIX: usize = 8192;
#[derive(Default)]
struct Retained {
    epoch: u64,
    next: u64,
    capture: bool,
    bytes: usize,
    rows: VecDeque<(usize, HttpRequestObservation)>,
    evicted: u64,
    skipped: u64,
}
#[derive(Clone)]
pub(crate) struct Inspector {
    retained: Arc<Mutex<Retained>>,
    active: Arc<Semaphore>,
}
impl Default for Inspector {
    fn default() -> Self {
        Self {
            retained: Default::default(),
            active: Arc::new(Semaphore::new(32)),
        }
    }
}
impl Inspector {
    pub fn inspect(&self, action: HttpInspectionAction) -> HttpInspectionSnapshot {
        let mut state = self.retained.lock().unwrap_or_else(|e| e.into_inner());
        match action {
            HttpInspectionAction::Snapshot => {}
            HttpInspectionAction::Clear | HttpInspectionAction::SetBodyCapture(_) => {
                state.epoch = state.epoch.wrapping_add(1);
                state.rows.clear();
                state.bytes = 0;
                state.evicted = 0;
                state.skipped = 0;
                if let HttpInspectionAction::SetBodyCapture(enabled) = action {
                    state.capture = enabled;
                }
            }
        }
        HttpInspectionSnapshot {
            body_capture: state.capture,
            observations: state.rows.iter().map(|(_, row)| row.clone()).collect(),
            evicted: state.evicted,
            skipped: state.skipped,
        }
    }
}
fn clipped(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}
#[derive(Default)]
struct ObservedBody {
    count: u64,
    prefix: Vec<u8>,
}

pub(crate) async fn observe(inspector: Inspector, request: Request, next: Next) -> Response {
    let Ok(_permit) = inspector.active.clone().try_acquire_owned() else {
        {
            let mut state = inspector.retained.lock().unwrap_or_else(|e| e.into_inner());
            state.skipped = state.skipped.saturating_add(1);
        }
        return next.run(request).await;
    };
    let (epoch, sequence, capture) = {
        let mut state = inspector.retained.lock().unwrap_or_else(|e| e.into_inner());
        state.next = state.next.saturating_add(1);
        (state.epoch, state.next, state.capture)
    };
    let mut row = HttpRequestObservation {
        sequence,
        received_unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX),
        method: clipped(request.method().as_str(), 32),
        path: clipped(request.uri().path(), 512),
        query_omitted: request.uri().query().is_some(),
        headers: Vec::new(),
        metadata_truncated: request.uri().path().len() > 512 || request.headers().len() > 32,
        prepared_status: 0,
        duration_ms: 0,
        observed_body_bytes: 0,
        body_prefix_hex: None,
        body_truncated: false,
    };
    for (name, value) in request.headers().iter().take(32) {
        let value = if matches!(name.as_str(), "content-type" | "content-length" | "accept") {
            value.to_str().unwrap_or("[non-text]")
        } else {
            "[redacted]"
        };
        row.metadata_truncated |= name.as_str().len() > 128 || value.len() > 256;
        row.headers
            .push((clipped(name.as_str(), 128), clipped(value, 256)));
    }
    let observed = Arc::new(Mutex::new(ObservedBody::default()));
    let bytes = observed.clone();
    let (parts, body) = request.into_parts();
    // BodyExt preserves both data and trailer frames, backpressure and body errors.
    let body = body.map_frame(move |frame| {
        if let Some(data) = frame.data_ref() {
            let mut bytes = bytes.lock().unwrap_or_else(|e| e.into_inner());
            bytes.count = bytes.count.saturating_add(data.len() as u64);
            if capture {
                let count = (PREFIX - bytes.prefix.len()).min(data.len());
                bytes.prefix.extend_from_slice(&data[..count]);
            }
        }
        frame
    });
    let started = Instant::now();
    let response = next.run(Request::from_parts(parts, Body::new(body))).await;
    row.duration_ms = started.elapsed().as_millis().try_into().unwrap_or(u64::MAX);
    row.prepared_status = response.status().as_u16();
    let bytes = observed.lock().unwrap_or_else(|e| e.into_inner());
    row.observed_body_bytes = bytes.count;
    if capture {
        row.body_prefix_hex = Some(hex::encode(&bytes.prefix));
        row.body_truncated = bytes.count > PREFIX as u64;
    }
    let size = serde_json::to_vec(&row).map_or(BYTES + 1, |bytes| bytes.len());
    let mut state = inspector.retained.lock().unwrap_or_else(|e| e.into_inner());
    if state.epoch == epoch && size <= BYTES {
        state.bytes += size;
        state.rows.push_back((size, row));
        while state.rows.len() > ROWS || state.bytes > BYTES {
            state.bytes -= state.rows.pop_front().expect("retained observation").0;
            state.evicted = state.evicted.saturating_add(1);
        }
    }
    response
}
