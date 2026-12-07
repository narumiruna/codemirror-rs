//! Framed, nonblocking child stdio for host-managed sessions.
use super::*;

/// Owns a trusted child process and bounded input and output buffers, not RPC IDs.
/// Drop closes the streams and terminates and reaps the direct child.
pub struct MessageStdio {
    pub(super) child: Child,
    pub(super) stdin: Option<UnixStream>,
    pub(super) stdout: Option<UnixStream>,
    pub(super) codec: StdioCodec,
    pub(super) outgoing: VecDeque<Outbound>,
    pub(super) incoming: VecDeque<Vec<u8>>,
    pub(super) disconnect_reason: Option<TransportError>,
}

impl MessageStdio {
    pub fn spawn(program: &Program) -> Result<Self, TransportError> {
        if !program.executable.is_absolute() {
            return Err(TransportError::InvalidProgram);
        }
        let codec = StdioCodec::new(MAX_HEADER_BYTES, MAX_BODY_BYTES)?;
        // Only the parent endpoints are nonblocking. We can close them without
        // waiting for an I/O worker, even if a descendant holds a child endpoint.
        let (stdin, child_stdin) = stdio_pair()?;
        let (stdout, child_stdout) = stdio_pair()?;
        let child = Command::new(&program.executable)
            .args(&program.args)
            .env_clear()
            .stdin(child_stdin)
            .stdout(child_stdout)
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| io_error("start LSP process", error))?;
        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout: Some(stdout),
            codec,
            outgoing: VecDeque::new(),
            incoming: VecDeque::new(),
            disconnect_reason: None,
        })
    }

    /// Check capacity before admitting another message from the session.
    pub fn writable(&self) -> bool {
        self.stdin.is_some() && self.disconnect_reason.is_none() && self.outgoing.len() < MAX_QUEUED
    }
    /// Queue one complete JSON body without converting UTF-16 string escapes.
    pub fn send(&mut self, body: &str) -> Result<(), TransportError> {
        if self.stdin.is_none() || self.disconnect_reason.is_some() {
            return Err(RpcError::InvalidSessionState.into());
        }
        if self.outgoing.len() >= MAX_QUEUED {
            return Err(TransportError::QueueFull);
        }
        self.push_frame(self.codec.frame_body(body.as_bytes())?, None);
        Ok(())
    }
    /// Make bounded read and write progress. Return at most one peer body.
    /// Disconnect the session and drop this transport on error.
    pub fn try_receive(&mut self) -> Result<Option<Vec<u8>>, TransportError> {
        if self.stdin.is_none() {
            return Err(RpcError::InvalidSessionState.into());
        }
        self.pump();
        if let Some(body) = self.incoming.pop_front() {
            return Ok(Some(body));
        }
        if let Some(error) = self.disconnect_reason.take() {
            self.stop();
            return Err(error);
        }
        Ok(None)
    }
    pub(super) fn pump(&mut self) -> bool {
        let mut progress = false;
        if self.disconnect_reason.is_none() {
            if self.incoming.is_empty() {
                progress = self.read_once();
            }
            if self.disconnect_reason.is_none() {
                match self.write_once() {
                    Ok(written) => progress |= written,
                    Err(error) => self.disconnect_reason = Some(error),
                }
            }
        }
        progress
    }
    pub(super) fn push_frame(&mut self, bytes: Vec<u8>, id: Option<RequestId>) {
        self.outgoing.push_back(Outbound {
            bytes,
            id,
            written: 0,
        });
    }

    fn read_once(&mut self) -> bool {
        let mut input = [0; IO_CHUNK_BYTES];
        match self.stdout.as_mut().unwrap().read(&mut input) {
            Ok(0) => {
                self.disconnect_reason = Some(match self.codec.finish() {
                    Ok(()) => TransportError::Eof(self.child.try_wait().ok().flatten()),
                    Err(error) => error.into(),
                });
                false
            }
            Ok(count) => {
                let incoming = &mut self.incoming;
                // Retain only this read's complete bodies. It can finish one
                // buffered body, plus frames entirely within the read chunk.
                if let Err(error) = self.codec.feed(&input[..count], |body| {
                    incoming.push_back(body.to_vec());
                }) {
                    self.disconnect_reason = Some(error.into());
                }
                true
            }
            Err(error) if retryable(&error) => false,
            Err(error) => {
                self.disconnect_reason = Some(io_error("read LSP stdout", error));
                false
            }
        }
    }

    pub(super) fn write_once(&mut self) -> Result<bool, TransportError> {
        let Some(frame) = self.outgoing.front_mut() else {
            return Ok(false);
        };
        let remaining = &frame.bytes[frame.written..];
        match self
            .stdin
            .as_mut()
            .unwrap()
            .write(&remaining[..remaining.len().min(IO_CHUNK_BYTES)])
        {
            Ok(0) => Err(io_error("write LSP stdin", io::ErrorKind::WriteZero.into())),
            Ok(count) => {
                frame.written += count;
                if frame.written == frame.bytes.len() {
                    self.outgoing.pop_front();
                }
                Ok(true)
            }
            Err(error) if retryable(&error) => Ok(false),
            Err(error) => Err(io_error("write LSP stdin", error)),
        }
    }

    pub(super) fn stop(&mut self) {
        self.stdin.take();
        self.stdout.take();
        self.outgoing.clear();
        self.incoming.clear();
        if !matches!(self.child.try_wait(), Ok(Some(_))) && self.child.kill().is_ok() {
            let _ = self.child.wait();
        }
    }
}

impl Drop for MessageStdio {
    fn drop(&mut self) {
        self.stop();
    }
}

pub(super) struct Outbound {
    bytes: Vec<u8>,
    pub(super) id: Option<RequestId>,
    pub(super) written: usize,
}
