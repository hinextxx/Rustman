use super::{NativeRuntimeMap, ResponseSnapshot};
use crate::gui::retention::{LOG_BYTES, LOG_ROWS, RESPONSE_BYTES, RESPONSE_CACHE_BYTES};
use rustman_application::domain::RequestId;
use std::collections::VecDeque;

const EVICTED: &str = "Response data evicted from the bounded memory cache. Send again to inspect or export it.";

pub(super) fn admit_websocket(active: usize) -> Result<(), String> {
    if active >= 32 {
        Err("Too many active WebSocket connections (32); disconnect one before connecting another".into())
    } else { Ok(()) }
}

pub(super) fn response_bytes(response: &ResponseSnapshot) -> usize {
    response.body.len()
        + response.binary.as_ref().map_or(0, |body| body.retained_bytes())
        + response.raw_body.as_ref().map_or(0, String::len)
        + response.http_attempt.as_ref().map_or(0, |attempt| attempt.retained_bytes())
        + response.headers.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>()
        + [&response.cookies, &response.pre_request_console, &response.post_request_console]
            .iter().map(|value| value.as_ref().map_or(0, String::len)).sum::<usize>()
        + response.test_results.iter().map(|test| test.name.len() + test.message.as_ref().map_or(0, String::len)).sum::<usize>()
        + response.image.as_ref().map_or(0, |image| image.bytes.len() + image.mime_type.len())
}

fn evict(response: &mut ResponseSnapshot, notice: &'static str) {
    *response = ResponseSnapshot {
        status_code: response.status_code.take(),
        duration: response.duration.take(),
        retention_notice: Some(notice),
        ..Default::default()
    };
}

#[derive(Default)]
pub(super) struct RuntimeRetention {
    order: VecDeque<RequestId>,
}

impl RuntimeRetention {
    pub(super) fn enforce(&mut self, runtimes: &mut NativeRuntimeMap, newest: RequestId) {
        self.enforce_limit(runtimes, newest, RESPONSE_CACHE_BYTES);
    }

    fn enforce_limit(&mut self, runtimes: &mut NativeRuntimeMap, newest: RequestId, limit: usize) {
        self.order.retain(|id| *id != newest && runtimes.contains_key(id));
        for id in runtimes.keys() {
            if *id != newest && !self.order.contains(id) { self.order.push_back(*id); }
        }
        self.order.push_back(newest);
        for runtime in runtimes.values_mut() {
            if response_bytes(&runtime.response) > RESPONSE_BYTES {
                evict(&mut runtime.response, "Response exceeds the 20 MiB retention limit. Response data was not retained; inspect execution details for the request outcome.");
            }
        }
        let mut bytes = runtimes.values().map(|runtime| response_bytes(&runtime.response)).sum::<usize>();
        while bytes > limit {
            let Some(id) = self.order.pop_front() else { break };
            if let Some(runtime) = runtimes.get_mut(&id) {
                bytes = bytes.saturating_sub(response_bytes(&runtime.response));
                evict(&mut runtime.response, EVICTED);
            }
        }
    }
}

pub(super) fn trim_websocket_messages(messages: &mut Vec<crate::gui::snapshot::WsMessageItem>) {
    let mut bytes = messages.iter().map(|row| row.retained_bytes()).sum::<usize>();
    let mut remove = 0;
    while messages.len() - remove > LOG_ROWS || bytes > LOG_BYTES {
        let row = &messages[remove];
        bytes -= row.retained_bytes();
        remove += 1;
    }
    messages.drain(..remove);
}
