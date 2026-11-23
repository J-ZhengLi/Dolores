use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const FRAME_BYTES: usize = 1024 * 1024;
pub const HELLO_BYTES: usize = 128 * 1024;
pub const PENDING_REQUESTS: usize = 32;
pub const MAX_ID: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    pub frame_bytes: usize,
    pub event_bytes: usize,
    pub pending_requests: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Hello {
    protocol: u32,
    schema: u32,
    host_version: String,
    baseline_digest: String,
    capabilities: Vec<String>,
    limits: Limits,
}

impl Hello {
    pub fn new(baseline_digest: String, capabilities: Vec<String>) -> Self {
        Self {
            protocol: 1,
            schema: 1,
            host_version: env!("CARGO_PKG_VERSION").into(),
            baseline_digest,
            capabilities,
            limits: Limits {
                frame_bytes: FRAME_BYTES,
                event_bytes: 64 * 1024,
                pending_requests: PENDING_REQUESTS,
            },
        }
    }

    pub fn negotiate(&self, remote: &Self, required: &[String]) -> Result<Limits, String> {
        use std::collections::BTreeSet;

        let valid_text = |text: &str| !text.is_empty() && text.len() <= 256;
        let offered: BTreeSet<_> = remote.capabilities.iter().collect();
        if remote.protocol != 1
            || remote.schema != 1
            || !valid_text(&remote.host_version)
            || !(128..=FRAME_BYTES).contains(&remote.limits.frame_bytes)
            || !(1..=64 * 1024).contains(&remote.limits.event_bytes)
            || remote.limits.event_bytes > remote.limits.frame_bytes
            || !(1..=PENDING_REQUESTS).contains(&remote.limits.pending_requests)
            || remote.capabilities.len() > 256
            || remote.capabilities.iter().any(|text| !valid_text(text))
            || offered.len() != remote.capabilities.len()
        {
            return Err("DSH Hello version, capabilities or limits are invalid.".into());
        }
        if self.baseline_digest != remote.baseline_digest {
            return Err("DSH baseline digest mismatch.".into());
        }
        if required.iter().any(|required| !offered.contains(required)) {
            return Err("DSH capability negotiation failed.".into());
        }
        Ok(Limits {
            frame_bytes: self.limits.frame_bytes.min(remote.limits.frame_bytes),
            event_bytes: self.limits.event_bytes.min(remote.limits.event_bytes),
            pending_requests: self
                .limits
                .pending_requests
                .min(remote.limits.pending_requests),
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ServiceError {
    UnknownMethod,
    HandlerFailed,
    ResponseTooLarge,
}

impl ServiceError {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::UnknownMethod => "DSH service: unknownMethod",
            Self::HandlerFailed => "DSH service: handlerFailed",
            Self::ResponseTooLarge => "DSH service: responseTooLarge",
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Frame {
    Hello {
        hello: Hello,
    },
    Call {
        id: u64,
        method: String,
        payload: Value,
    },
    Result {
        id: u64,
        payload: Value,
    },
    Error {
        id: u64,
        code: ServiceError,
    },
    Cancel {
        id: u64,
    },
}

pub(super) fn valid_method(method: &str) -> bool {
    let mut bytes = method.bytes();
    method.len() <= 128
        && bytes.next().is_some_and(|byte| byte.is_ascii_alphabetic())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

pub(super) fn encode(frame: &Frame, limit: usize) -> Result<Vec<u8>, String> {
    struct Bounded {
        bytes: Vec<u8>,
        limit: usize,
    }
    impl std::io::Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut output = Bounded {
        bytes: vec![0; 4],
        limit: limit + 4,
    };
    serde_json::to_writer(&mut output, frame)
        .map_err(|_| "DSH frame exceeds the negotiated byte limit.".to_owned())?;
    let count = (output.bytes.len() - 4) as u32;
    output.bytes[..4].copy_from_slice(&count.to_be_bytes());
    Ok(output.bytes)
}

#[derive(Default)]
pub(super) struct Decoder {
    buffer: Vec<u8>,
    offset: usize,
}

impl Decoder {
    pub fn append(&mut self, bytes: &[u8]) {
        self.buffer.drain(..self.offset);
        self.offset = 0;
        self.buffer.extend_from_slice(bytes);
    }

    pub fn pending(&self) -> bool {
        self.buffer.len() != self.offset
    }

    pub fn next(&mut self, limit: usize) -> Result<Option<Frame>, String> {
        let available = &self.buffer[self.offset..];
        let Some(prefix) = available.first_chunk::<4>() else {
            return Ok(None);
        };
        let bytes = u32::from_be_bytes(*prefix) as usize;
        if bytes == 0 || bytes > limit {
            return Err("DSH frame exceeds the negotiated byte limit.".into());
        }
        let Some(body) = available.get(4..4 + bytes) else {
            return Ok(None);
        };
        let frame =
            serde_json::from_slice(body).map_err(|_| "Invalid DSH protocol frame.".to_owned())?;
        self.offset += 4 + bytes;
        Ok(Some(frame))
    }
}
