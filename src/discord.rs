use crate::models::ActivityPayload;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::mpsc::{self, TryRecvError};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING, ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcessId, WaitForSingleObject};

const OP_HANDSHAKE: i32 = 0;
const OP_FRAME: i32 = 1;
const OP_CLOSE: i32 = 2;
const OP_PING: i32 = 3;
const OP_PONG: i32 = 4;
const TIMEOUT_MS: u32 = 3000;
// Discord may spend several seconds resolving an unknown client ID.
const STACK_HANDSHAKE_MS: u32 = 15_000;
const MAX_FRAME: usize = 1024 * 1024;

fn wide(text: &str) -> Vec<u16> {
    OsString::from(text).encode_wide().chain(Some(0)).collect()
}

fn nonce() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_string()
}

pub struct DiscordIpc {
    handle: Option<OwnedHandle>,
    pub last_error: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum HandshakeError {
    InvalidId,
    Other(String),
}

impl std::fmt::Display for HandshakeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidId => f.write_str("Invalid Application ID. Copy one from the portal."),
            Self::Other(message) => f.write_str(message),
        }
    }
}

fn check_ready(opcode: i32, reply: &Value) -> Result<(), HandshakeError> {
    if opcode == OP_FRAME && reply["evt"] == "READY" {
        return Ok(());
    }
    let reason = reply["message"]
        .as_str()
        .or_else(|| reply["data"]["message"].as_str())
        .unwrap_or("check the Application ID");
    if reason.eq_ignore_ascii_case("Invalid Client ID")
        || reason.eq_ignore_ascii_case("Invalid Application ID")
    {
        return Err(HandshakeError::InvalidId);
    }
    Err(HandshakeError::Other(format!(
        "Discord rejected the handshake: {reason}"
    )))
}

/// Dropping this receiver abandons the attempt. Only the stack owner can
/// publish, after checking that the app, ID and PID are still current.
pub struct Handshake(mpsc::Receiver<Result<DiscordIpc, HandshakeError>>);

impl Handshake {
    pub fn start(id: &str) -> Self {
        let (send, receive) = mpsc::channel();
        let id = id.to_owned();
        let _ = std::thread::Builder::new()
            .name("discord-handshake".into())
            .spawn(move || {
                let mut ipc = DiscordIpc::new();
                let result = ipc.open(&id, STACK_HANDSHAKE_MS).map(|()| ipc);
                let _ = send.send(result);
            });
        Self(receive)
    }

    pub fn poll(&self) -> Option<Result<DiscordIpc, HandshakeError>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(HandshakeError::Other(
                "Discord connection worker stopped".into(),
            ))),
        }
    }
}

impl DiscordIpc {
    pub fn new() -> Self {
        Self {
            handle: None,
            last_error: None,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.handle.is_some()
    }

    pub fn disconnect(&mut self) {
        self.handle = None;
    }

    fn pipe(&self) -> io::Result<HANDLE> {
        self.handle
            .as_ref()
            .map(|h| HANDLE(h.as_raw_handle()))
            .ok_or_else(|| io::Error::other("Not connected"))
    }

    pub fn connect(&mut self, application_id: &str) -> bool {
        self.disconnect();
        self.last_error = None;
        if let Err(err) = self.open(application_id, TIMEOUT_MS) {
            self.disconnect();
            self.last_error = Some(err.to_string());
            return false;
        }
        true
    }

    fn open(&mut self, application_id: &str, timeout: u32) -> Result<(), HandshakeError> {
        let application_id = application_id.trim();
        if application_id.is_empty() {
            return Err(HandshakeError::Other(
                "Discord Application ID is not configured.".into(),
            ));
        }
        if !crate::models::valid_application_id(application_id) {
            return Err(HandshakeError::InvalidId);
        }

        for i in 0..10 {
            let path = wide(&format!(r"\\.\pipe\discord-ipc-{i}"));
            let handle = unsafe {
                CreateFileW(
                    windows::core::PCWSTR(path.as_ptr()),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                    None,
                )
            };
            let Ok(handle) = handle else { continue };

            // CreateFileW transferred ownership of this new pipe handle.
            self.handle = Some(unsafe { OwnedHandle::from_raw_handle(handle.0) });
            let handshake = json!({ "v": 1, "client_id": application_id });
            let (opcode, response) = self
                .send_frame(OP_HANDSHAKE, &handshake)
                .and_then(|_| self.read_frame(timeout))
                .map_err(|err| HandshakeError::Other(format!("Discord handshake failed: {err}")))?;
            return check_ready(opcode, &serde_json::from_str(&response).unwrap_or_default());
        }

        Err(HandshakeError::Other(
            "Discord desktop client not found (discord-ipc-0..9 unavailable).".into(),
        ))
    }

    pub fn set_activity(&mut self, activity: Option<&ActivityPayload>) -> io::Result<()> {
        self.set_activity_for(unsafe { GetCurrentProcessId() }, activity)
    }

    pub fn set_activity_for(
        &mut self,
        pid: u32,
        activity: Option<&ActivityPayload>,
    ) -> io::Result<()> {
        if self.handle.is_none() {
            return Err(io::Error::other("Not connected to Discord IPC."));
        }
        let request = nonce();
        let payload = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": pid, "activity": activity },
            "nonce": request,
        });
        if let Err(err) = self
            .send_frame(OP_FRAME, &payload)
            .and_then(|_| self.wait_for_reply(OP_FRAME, &request))
        {
            self.disconnect();
            return Err(err);
        }
        Ok(())
    }

    pub fn ping(&mut self) -> io::Result<()> {
        if self.handle.is_none() {
            return Err(io::Error::other("Not connected to Discord IPC."));
        }
        let request = nonce();
        let payload = json!({ "nonce": request });
        if let Err(err) = self
            .send_frame(OP_PING, &payload)
            .and_then(|_| self.wait_for_reply(OP_PONG, &request))
        {
            self.disconnect();
            return Err(err);
        }
        Ok(())
    }

    fn wait_for_reply(&mut self, expected: i32, request: &str) -> io::Result<()> {
        for _ in 0..8 {
            let (opcode, raw) = self.read_frame(TIMEOUT_MS)?;
            if opcode == OP_CLOSE {
                return Err(io::Error::other("Discord closed the connection"));
            }
            if opcode == OP_PONG && expected == OP_PONG {
                return Ok(());
            }
            let response: Value = serde_json::from_str(&raw).map_err(io::Error::other)?;
            if opcode == OP_PING {
                self.send_frame(OP_PONG, &response)?;
            } else if opcode == expected && response["nonce"] == request {
                if response["evt"] == "ERROR" {
                    return Err(io::Error::other(
                        response["data"]["message"]
                            .as_str()
                            .unwrap_or("Discord rejected the activity")
                            .to_owned(),
                    ));
                }
                return Ok(());
            }
        }
        Err(io::Error::other("No matching Discord reply"))
    }

    fn send_frame(&self, opcode: i32, payload: &Value) -> io::Result<()> {
        let handle = self.pipe()?;
        let json = serde_json::to_vec(payload).map_err(io::Error::other)?;
        let mut frame = Vec::with_capacity(8 + json.len());
        frame.extend_from_slice(&opcode.to_le_bytes());
        frame.extend_from_slice(&(json.len() as i32).to_le_bytes());
        frame.extend_from_slice(&json);
        io_with_timeout(handle, &mut frame, true, TIMEOUT_MS)?;
        Ok(())
    }

    fn read_frame(&mut self, timeout: u32) -> io::Result<(i32, String)> {
        let handle = self.pipe()?;
        let mut header = [0u8; 8];
        io_with_timeout(handle, &mut header, false, timeout)?;
        let opcode = i32::from_le_bytes(header[0..4].try_into().unwrap());
        let length = i32::from_le_bytes(header[4..8].try_into().unwrap());
        if !(0..=MAX_FRAME as i32).contains(&length) {
            self.disconnect();
            return Err(io::Error::other(format!(
                "Invalid Discord IPC frame length: {length}"
            )));
        }
        let mut body = vec![0u8; length as usize];
        if !body.is_empty() {
            io_with_timeout(handle, &mut body, false, TIMEOUT_MS)?;
        }
        Ok((opcode, String::from_utf8_lossy(&body).into_owned()))
    }
}

fn io_with_timeout(
    handle: HANDLE,
    buffer: &mut [u8],
    write: bool,
    timeout_ms: u32,
) -> io::Result<usize> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms as u64);
    let mut total = 0usize;

    while total < buffer.len() {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Discord IPC timed out",
            ));
        }
        let wait_ms = remaining.as_millis().min(u32::MAX as u128) as u32;

        let chunk = io_chunk(handle, &mut buffer[total..], write, wait_ms)?;
        if chunk == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Discord IPC closed",
            ));
        }
        total += chunk;
    }
    Ok(total)
}

fn io_chunk(handle: HANDLE, buffer: &mut [u8], write: bool, wait_ms: u32) -> io::Result<usize> {
    unsafe {
        let event =
            CreateEventW(None, true, false, None).map_err(|e| io::Error::other(e.to_string()))?;
        let mut overlapped = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };

        let result = if write {
            WriteFile(handle, Some(buffer), None, Some(&mut overlapped))
        } else {
            ReadFile(handle, Some(buffer), None, Some(&mut overlapped))
        };

        // A synchronous failure (e.g. a closed pipe) won't signal the event.
        if let Err(err) = result
            && err.code() != ERROR_IO_PENDING.to_hresult()
        {
            let _ = CloseHandle(event);
            return Err(io::Error::other(err.to_string()));
        }
        let wait = WaitForSingleObject(event, wait_ms);
        if wait != WAIT_OBJECT_0 {
            let _ = CancelIoEx(handle, Some(&overlapped));
            // The OS may still access the buffer until cancellation completes.
            let _ = GetOverlappedResult(handle, &overlapped, &mut 0, true);
            let _ = CloseHandle(event);
            if wait == WAIT_TIMEOUT {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Discord IPC timed out",
                ));
            }
            return Err(io::Error::other("Discord IPC wait failed"));
        }

        let mut bytes = 0u32;
        let res = GetOverlappedResult(handle, &overlapped, &mut bytes, false);
        let _ = CloseHandle(event);
        res.map_err(|e| io::Error::other(e.to_string()))?;
        Ok(bytes as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_invalid_ids_from_transient_handshake_failures() {
        assert_eq!(check_ready(OP_FRAME, &json!({"evt":"READY"})), Ok(()));
        assert_eq!(
            check_ready(
                OP_CLOSE,
                &json!({"code":4000,"message":"Invalid Client ID"})
            ),
            Err(HandshakeError::InvalidId)
        );
        assert_eq!(
            check_ready(
                OP_FRAME,
                &json!({"evt":"ERROR","data":{"message":"Invalid Client ID"}})
            ),
            Err(HandshakeError::InvalidId)
        );
        assert!(matches!(
            check_ready(OP_CLOSE, &json!({"code":4000,"message":"Server busy"})),
            Err(HandshakeError::Other(_))
        ));
    }
}
