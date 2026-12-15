use super::{websocket::WebSocketEvent, NativeControllerEvent};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub(super) async fn forward_websocket_events(
    mut receiver: mpsc::Receiver<WebSocketEvent>,
    sender: mpsc::Sender<NativeControllerEvent>,
    cancellation: CancellationToken,
) {
    loop {
        let event = tokio::select! {
            biased;
            _ = cancellation.cancelled() => break,
            _ = sender.closed() => break,
            event = receiver.recv() => event,
        };
        let Some(event) = event else { break };
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => break,
            result = sender.send(NativeControllerEvent::WebSocket(event)) => {
                if result.is_err() { break; }
            }
        }
    }
}
