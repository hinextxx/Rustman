//! Bounded receive presentation, not protocol framing on the transport or wire.
use bytes::BytesMut;
use std::collections::VecDeque;
use tokio_util::codec::{AnyDelimiterCodec, Decoder};

pub const MAX_FRAME_BYTES: usize = 8192;
const MAX_FRAMES: usize = 128;
const RETAINED_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReceiveMode {
    #[default]
    Raw,
    Delimiter(u8),
    Fixed(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextEnding {
    #[default]
    None,
    Lf,
    Cr,
    CrLf,
}
impl TextEnding {
    pub fn append(
        self,
        payload: &mut Vec<u8>,
        text: bool,
        limit: usize,
    ) -> Result<(), &'static str> {
        if !text && self != Self::None {
            return Err("Automatic line endings apply to Text only; select None for Hex");
        }
        let suffix: &[u8] = match self {
            Self::None => b"",
            Self::Lf => b"\n",
            Self::Cr => b"\r",
            Self::CrLf => b"\r\n",
        };
        if payload.len().saturating_add(suffix.len()) > limit {
            return Err("Payload including line ending exceeds the send limit");
        }
        payload.extend_from_slice(suffix);
        Ok(())
    }
}

pub struct StreamView {
    mode: ReceiveMode,
    codec: Option<AnyDelimiterCodec>,
    pending: BytesMut,
    frames: VecDeque<Vec<u8>>,
    retained: usize,
    pub completed: u64,
    pub evicted: u64,
    pub oversized: u64,
    pub incomplete_discarded: u64,
}
impl Default for StreamView {
    fn default() -> Self {
        Self {
            mode: ReceiveMode::Raw,
            codec: None,
            pending: BytesMut::new(),
            frames: VecDeque::new(),
            retained: 0,
            completed: 0,
            evicted: 0,
            oversized: 0,
            incomplete_discarded: 0,
        }
    }
}
impl StreamView {
    pub fn configure(&mut self, mode: ReceiveMode) -> Result<(), &'static str> {
        if matches!(mode, ReceiveMode::Fixed(size) if size == 0 || size > MAX_FRAME_BYTES) {
            return Err("Fixed-length view requires 1-8192 bytes per frame");
        }
        *self = Self {
            mode,
            ..Self::default()
        };
        self.reset_codec();
        Ok(())
    }
    fn reset_codec(&mut self) {
        self.codec = match self.mode {
            ReceiveMode::Delimiter(byte) => Some(AnyDelimiterCodec::new_with_max_length(
                vec![byte],
                vec![byte],
                MAX_FRAME_BYTES,
            )),
            _ => None,
        };
    }
    /// Complete views and partial state belong to one connection generation only.
    pub fn begin(&mut self) {
        let mode = self.mode;
        *self = Self {
            mode,
            ..Self::default()
        };
        self.reset_codec();
    }
    pub fn end(&mut self) {
        self.incomplete_discarded = self
            .incomplete_discarded
            .saturating_add(self.pending.len() as u64);
        self.pending.clear();
        self.reset_codec();
    }
    pub fn pending_bytes(&self) -> usize {
        self.pending.len()
    }
    pub fn frames(&self) -> &VecDeque<Vec<u8>> {
        &self.frames
    }
    pub fn mode(&self) -> ReceiveMode {
        self.mode
    }
    pub fn feed(&mut self, input: &[u8]) {
        if self.mode == ReceiveMode::Raw {
            return;
        }
        // Bound transient allocation too, even when an event contains many frames.
        for chunk in input.chunks(4096) {
            self.pending.extend_from_slice(chunk);
            loop {
                let frame = match self.mode {
                    ReceiveMode::Raw => return,
                    ReceiveMode::Fixed(size) if self.pending.len() >= size => {
                        Some(self.pending.split_to(size).to_vec())
                    }
                    ReceiveMode::Fixed(_) => None,
                    ReceiveMode::Delimiter(_) => match self
                        .codec
                        .as_mut()
                        .expect("delimiter codec")
                        .decode(&mut self.pending)
                    {
                        Ok(frame) => frame.map(|frame| frame.to_vec()),
                        Err(_) => {
                            self.oversized = self.oversized.saturating_add(1);
                            continue;
                        }
                    },
                };
                let Some(frame) = frame else {
                    break;
                };
                self.completed = self.completed.saturating_add(1);
                self.retained += frame.len();
                self.frames.push_back(frame);
                while self.frames.len() > MAX_FRAMES || self.retained > RETAINED_BYTES {
                    self.retained -= self.frames.pop_front().expect("nonempty retention").len();
                    self.evicted = self.evicted.saturating_add(1);
                }
            }
        }
    }
}
