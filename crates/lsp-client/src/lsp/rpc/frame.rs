use std::{fmt, io};

use serde_json::Value;

#[cfg(any(unix, test))]
use crate::lsp::{Utf16DocumentEvent, Utf16RenameParams, rpc::RequestId};
#[cfg(unix)]
use crate::lsp::{features::Utf16CompletionRequest, signature::Utf16SignatureRequest};

const DELIMITER: &[u8] = b"\r\n\r\n";
const MIN_HEADER_BYTES: usize = b"Content-Length: 0\r\n\r\n".len();

/// An error in the LSP byte stream or its configured limits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameError {
    InvalidLimits,
    HeaderTooLarge,
    BodyTooLarge,
    InvalidHeader(&'static str),
    Truncated,
    Poisoned,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLimits => f.write_str("invalid LSP frame limits"),
            Self::HeaderTooLarge => f.write_str("LSP frame header exceeds its byte limit"),
            Self::BodyTooLarge => f.write_str("LSP frame body exceeds its byte limit"),
            Self::InvalidHeader(reason) => write!(f, "invalid LSP frame header: {reason}"),
            Self::Truncated => f.write_str("LSP byte stream ended within a frame"),
            Self::Poisoned => f.write_str("LSP frame decoder cannot continue after an error"),
        }
    }
}

impl std::error::Error for FrameError {}

#[derive(Clone, Copy, Debug)]
enum DecodeState {
    Header,
    Body(usize),
    Failed,
}

/// Incremental LSP `Content-Length` framing for a byte stream, such as stdio.
///
/// The limits apply to each frame, not to the input chunk size. The decoder
/// buffers at most one header or body at a time. It ignores headers other than
/// `Content-Length`; the caller can decode the body as UTF-8 JSON.
#[derive(Debug)]
pub struct StdioCodec {
    max_header_bytes: usize,
    max_body_bytes: usize,
    state: DecodeState,
    buffer: Vec<u8>,
}

impl StdioCodec {
    /// Header limits include the `\r\n\r\n` delimiter. Body limits count bytes.
    pub fn new(max_header_bytes: usize, max_body_bytes: usize) -> Result<Self, FrameError> {
        if max_header_bytes < MIN_HEADER_BYTES
            || max_body_bytes == 0
            || max_header_bytes > (isize::MAX as usize).saturating_sub(max_body_bytes)
        {
            return Err(FrameError::InvalidLimits);
        }
        Ok(Self {
            max_header_bytes,
            max_body_bytes,
            state: DecodeState::Header,
            buffer: Vec::new(),
        })
    }

    /// Encode one JSON value as a UTF-8 LSP frame. This does not change the
    /// decoder state or validate the JSON-RPC envelope.
    pub fn encode(&self, value: &Value) -> Result<Vec<u8>, FrameError> {
        self.encode_body(|body| serde_json::to_writer(body, value))
    }

    #[cfg(any(unix, test))]
    pub(in crate::lsp) fn encode_utf16_document(
        &self,
        event: &Utf16DocumentEvent,
    ) -> Result<Vec<u8>, FrameError> {
        self.encode_body(|body| event.write_json(body))
    }

    #[cfg(any(unix, test))]
    pub(in crate::lsp) fn encode_utf16_rename(
        &self,
        id: RequestId,
        params: &Utf16RenameParams,
    ) -> Result<Vec<u8>, FrameError> {
        self.encode_utf16_request(id, "textDocument/rename", |body| params.write_json(body))
    }

    #[cfg(unix)]
    pub(in crate::lsp) fn encode_utf16_completion(
        &self,
        id: RequestId,
        request: &Utf16CompletionRequest,
    ) -> Result<Vec<u8>, FrameError> {
        self.encode_utf16_request(id, request.method(), |body| request.write_params_json(body))
    }

    #[cfg(unix)]
    pub(in crate::lsp) fn encode_utf16_signature(
        &self,
        id: RequestId,
        request: &Utf16SignatureRequest,
    ) -> Result<Vec<u8>, FrameError> {
        self.encode_utf16_request(id, request.method(), |body| request.write_params_json(body))
    }

    #[cfg(any(unix, test))]
    fn encode_utf16_request(
        &self,
        id: RequestId,
        method: &'static str,
        write_params: impl FnOnce(&mut BoundedBody) -> fmt::Result,
    ) -> Result<Vec<u8>, FrameError> {
        use fmt::Write as _;

        // Only fixed, JSON-safe LSP method names reach this encoder.
        self.encode_body(|body| {
            write!(
                body,
                "{{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":\"{method}\",\"params\":",
                id.get()
            )?;
            write_params(body)?;
            body.write_char('}')
        })
    }

    fn encode_body<E>(
        &self,
        write: impl FnOnce(&mut BoundedBody) -> Result<(), E>,
    ) -> Result<Vec<u8>, FrameError> {
        let mut body = BoundedBody {
            bytes: Vec::new(),
            max: self.max_body_bytes,
        };
        write(&mut body).map_err(|_| FrameError::BodyTooLarge)?;
        self.frame_body(&body.bytes)
    }

    /// Frame an already encoded JSON body, including lossless session output. The limits
    /// apply to UTF-8 bytes. This method does not parse or change the JSON.
    pub fn frame_body(&self, body: &[u8]) -> Result<Vec<u8>, FrameError> {
        if body.len() > self.max_body_bytes {
            return Err(FrameError::BodyTooLarge);
        }
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        if header.len() > self.max_header_bytes {
            return Err(FrameError::HeaderTooLarge);
        }
        let mut frame = Vec::with_capacity(header.len() + body.len());
        frame.extend_from_slice(header.as_bytes());
        frame.extend_from_slice(body);
        Ok(frame)
    }

    /// Deliver complete bodies in stream order, including empty bodies. The
    /// caller can discard a malformed JSON body and continue at the next frame.
    /// A framing error stops decoding; use a new codec for a new stream. Bodies
    /// delivered before the error are still valid receive events.
    pub fn feed(&mut self, input: &[u8], on_body: impl FnMut(&[u8])) -> Result<(), FrameError> {
        if matches!(self.state, DecodeState::Failed) {
            return Err(FrameError::Poisoned);
        }
        let result = self.decode(input, on_body);
        if result.is_err() {
            self.state = DecodeState::Failed;
            self.buffer.clear();
        }
        result
    }

    /// Check for a partial frame when the transport reaches EOF.
    pub fn finish(&mut self) -> Result<(), FrameError> {
        match self.state {
            DecodeState::Header if self.buffer.is_empty() => Ok(()),
            DecodeState::Failed => Err(FrameError::Poisoned),
            _ => {
                self.state = DecodeState::Failed;
                self.buffer.clear();
                Err(FrameError::Truncated)
            }
        }
    }

    fn decode(
        &mut self,
        mut input: &[u8],
        mut on_body: impl FnMut(&[u8]),
    ) -> Result<(), FrameError> {
        while !input.is_empty() {
            match self.state {
                DecodeState::Header => {
                    self.buffer.push(input[0]);
                    input = &input[1..];
                    if let Some(header) = self.buffer.strip_suffix(DELIMITER) {
                        let length = content_length(header)?;
                        if length > self.max_body_bytes {
                            return Err(FrameError::BodyTooLarge);
                        }
                        self.buffer.clear();
                        if length == 0 {
                            on_body(&[]);
                        } else {
                            self.state = DecodeState::Body(length);
                        }
                    } else if self.buffer.len() == self.max_header_bytes {
                        return Err(FrameError::HeaderTooLarge);
                    }
                }
                DecodeState::Body(length) => {
                    let take = (length - self.buffer.len()).min(input.len());
                    self.buffer.extend_from_slice(&input[..take]);
                    input = &input[take..];
                    if self.buffer.len() == length {
                        on_body(&self.buffer);
                        self.buffer.clear();
                        self.state = DecodeState::Header;
                    }
                }
                DecodeState::Failed => return Err(FrameError::Poisoned),
            }
        }
        Ok(())
    }
}

fn content_length(header: &[u8]) -> Result<usize, FrameError> {
    let header =
        std::str::from_utf8(header).map_err(|_| FrameError::InvalidHeader("non-ASCII bytes"))?;
    let mut length = None;
    for line in header.split("\r\n") {
        let (name, value) = line
            .split_once(':')
            .ok_or(FrameError::InvalidHeader("expected a header field"))?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
            || !value
                .bytes()
                .all(|byte| byte == b'\t' || (b' '..=b'~').contains(&byte))
        {
            return Err(FrameError::InvalidHeader("invalid field name or value"));
        }
        if name.eq_ignore_ascii_case("Content-Length") {
            if length.is_some() {
                return Err(FrameError::InvalidHeader("duplicate Content-Length"));
            }
            let value = value.trim_matches([' ', '\t']);
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(FrameError::InvalidHeader("invalid Content-Length"));
            }
            length = Some(value.parse().map_err(|_| FrameError::BodyTooLarge)?);
        }
    }
    length.ok_or(FrameError::InvalidHeader("missing Content-Length"))
}

struct BoundedBody {
    bytes: Vec<u8>,
    max: usize,
}

impl io::Write for BoundedBody {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.max - self.bytes.len() {
            return Err(io::Error::other("LSP frame body exceeds its byte limit"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(any(unix, test))]
impl fmt::Write for BoundedBody {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        io::Write::write_all(self, text.as_bytes()).map_err(|_| fmt::Error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsp::{Position, rpc::PendingRequests};
    use std::num::NonZeroUsize;

    #[test]
    fn utf16_rename_frame_uses_byte_limits() {
        let (id, _) = PendingRequests::new(NonZeroUsize::MIN)
            .request("textDocument/rename", None)
            .unwrap();
        let params = Utf16RenameParams {
            uri: "file:///é".into(),
            position: Position {
                line: 1,
                character: 2,
            },
            new_name: vec![0xd800, 0xd83d, 0xde00, 0x0a, 0xdc00],
        };
        let json = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"textDocument/rename\",\"params\":{}}}",
            params.to_json()
        );
        let header = format!("Content-Length: {}\r\n\r\n", json.len());
        assert_eq!(
            StdioCodec::new(header.len(), json.len() - 1)
                .unwrap()
                .encode_utf16_rename(id, &params),
            Err(FrameError::BodyTooLarge),
        );
        assert_eq!(
            StdioCodec::new(header.len() - 1, json.len())
                .unwrap()
                .encode_utf16_rename(id, &params),
            Err(FrameError::HeaderTooLarge),
        );
        let frame = StdioCodec::new(header.len(), json.len())
            .unwrap()
            .encode_utf16_rename(id, &params)
            .unwrap();
        assert_eq!(frame, (header + &json).as_bytes());
    }

    #[cfg(unix)]
    #[test]
    fn utf16_completion_frame_uses_byte_limits() {
        use crate::lsp::{
            Utf16DocumentWorkspace,
            features::{Utf16CompletionTrigger, completion_request_utf16},
        };
        use codemirror_state::utf16::{EditorSelection, EditorState, Text};

        let mut workspace = Utf16DocumentWorkspace::default();
        let (doc, _) = workspace
            .open_file("file:///é", "", Text::default())
            .unwrap();
        let state = EditorState::new(Text::default(), EditorSelection::single(0, 0)).unwrap();
        let request = completion_request_utf16(
            &workspace,
            &doc,
            &state,
            0,
            Utf16CompletionTrigger::Character(0xd800),
        )
        .unwrap()
        .unwrap();
        let (id, _) = PendingRequests::new(NonZeroUsize::MIN)
            .request(request.method(), None)
            .unwrap();
        let json = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"textDocument/completion\",\"params\":{}}}",
            request.params_json(),
        );
        let header = format!("Content-Length: {}\r\n\r\n", json.len());
        let encode = |limit| {
            StdioCodec::new(header.len(), limit)
                .unwrap()
                .encode_utf16_completion(id, &request)
        };
        assert_eq!(encode(json.len() - 1), Err(FrameError::BodyTooLarge));
        assert_eq!(encode(json.len()).unwrap(), (header + &json).as_bytes());
    }

    #[test]
    fn utf16_document_frame_uses_byte_limits() {
        let event = Utf16DocumentEvent::DidOpen {
            uri: "file:///é".into(),
            language_id: "plaintext".into(),
            version: 0,
            text: vec![0xd83d, 0xde00, 0xd800, 10],
        };
        let json = event.to_json();
        let header = format!("Content-Length: {}\r\n\r\n", json.len());
        let codec = |header, body| StdioCodec::new(header, body).unwrap();
        assert_eq!(
            codec(header.len(), json.len() - 1).encode_utf16_document(&event),
            Err(FrameError::BodyTooLarge)
        );
        assert_eq!(
            codec(header.len() - 1, json.len()).encode_utf16_document(&event),
            Err(FrameError::HeaderTooLarge)
        );
        let frame = codec(header.len(), json.len())
            .encode_utf16_document(&event)
            .unwrap();
        assert_eq!(frame, (header + &json).as_bytes());
    }
}
