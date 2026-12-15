use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use rustman_iot_api::{DiagnosticDirection, DiagnosticEvent};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

#[derive(Clone, Debug, Default)]
pub(crate) struct DiagnosticCapture {
    inner: Arc<Mutex<CapturedFrames>>,
}

#[derive(Debug, Default)]
struct CapturedFrames {
    request: Vec<u8>,
    response: Vec<u8>,
    eof: bool,
}

impl DiagnosticCapture {
    pub(crate) fn begin_operation(&self) {
        let mut frames = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        frames.request.clear();
        frames.response.clear();
        frames.eof = false;
    }

    pub(crate) fn peer_closed(&self) -> bool {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).eof
    }

    pub(crate) fn events(&self, protocol: &rustman_iot_api::ProtocolId) -> Vec<DiagnosticEvent> {
        let frames = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut events = Vec::with_capacity(2);
        if !frames.request.is_empty() {
            events.push(DiagnosticEvent {
                direction: DiagnosticDirection::Request,
                summary: format!("{protocol} request ({} bytes)", frames.request.len()),
                raw: frames.request.clone(),
            });
        }
        if !frames.response.is_empty() {
            events.push(DiagnosticEvent {
                direction: DiagnosticDirection::Response,
                summary: format!("{protocol} response ({} bytes)", frames.response.len()),
                raw: frames.response.clone(),
            });
        }
        events
    }
}

#[derive(Debug)]
pub(crate) struct RecordingStream<T> {
    inner: T,
    capture: DiagnosticCapture,
}

impl<T> RecordingStream<T> {
    pub(crate) fn new(inner: T, capture: DiagnosticCapture) -> Self {
        Self { inner, capture }
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for RecordingStream<T> {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let previous_len = buffer.filled().len();
        let had_capacity = buffer.remaining() != 0;
        match Pin::new(&mut this.inner).poll_read(context, buffer) {
            Poll::Ready(Ok(())) => {
                let new_bytes = &buffer.filled()[previous_len..];
                let mut frames = this
                    .capture
                    .inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let count = new_bytes
                    .len()
                    .min(4096usize.saturating_sub(frames.response.len()));
                frames.response.extend_from_slice(&new_bytes[..count]);
                // Observe EOF through AsyncRead: tokio-modbus 0.17 may report stale errno instead.
                frames.eof |= had_capacity && new_bytes.is_empty();
                Poll::Ready(Ok(()))
            }
            result => result,
        }
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for RecordingStream<T> {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        match Pin::new(&mut this.inner).poll_write(context, buffer) {
            Poll::Ready(Ok(written)) => {
                this.capture
                    .inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .request
                    .extend_from_slice(&buffer[..written]);
                Poll::Ready(Ok(written))
            }
            result => result,
        }
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(context)
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(context)
    }
}
