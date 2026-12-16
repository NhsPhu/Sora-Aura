//! Native Win32 Named Pipe IPC server (`\\.\pipe\sora-aura-v1`) on 1 dedicated `std::thread`.
//!
//! Security:
//! - Rejects remote/network clients via `PIPE_REJECT_REMOTE_CLIENTS`.
//! - Applies a protected per-user DACL (`D:P(A;;GA;;;<current-user-SID>)(A;;GA;;;SY)`) via
//!   `ConvertStringSecurityDescriptorToSecurityDescriptorW` so other local users cannot send IPC commands.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::mem::{ManuallyDrop, size_of};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rwe_core::ipc::{
    IpcEnvelope, IpcRequest, IpcResponse, read_frame, write_frame,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, FALSE, GENERIC_READ,
    GENERIC_WRITE, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree, WIN32_ERROR,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, FlushFileBuffers, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_core::{BOOL, PCWSTR, PWSTR};

/// Blocking synchronous `ConnectNamedPipe(handle, NULL)` wrapper (avoids requiring optional `Win32_System_IO` feature).
unsafe fn connect_named_pipe_sync(handle: HANDLE) -> windows_core::Result<()> {
    windows_core::link!("kernel32.dll" "system" fn ConnectNamedPipe(
        hnamedpipe: HANDLE,
        lpoverlapped: *mut core::ffi::c_void
    ) -> BOOL);
    // SAFETY: Caller passes a valid server-side named pipe handle and NULL overlapped for blocking wait.
    unsafe { ConnectNamedPipe(handle, core::ptr::null_mut()).ok() }
}

const PIPE_BUFFER_BYTES: u32 = 65_536;
const PIPE_DEFAULT_TIMEOUT_MS: u32 = 5_000;
/// Win32 `FILE_FLAG_FIRST_PIPE_INSTANCE` (`0x00080000`) preventing pipe squatting.
const FILE_FLAG_FIRST_PIPE_INSTANCE_RAW: u32 = 0x0008_0000;
/// Maximum time to wait for a connected IPC client to send its next frame header.
const CLIENT_FRAME_WAIT_TIMEOUT: Duration = Duration::from_secs(15);

/// Inbound IPC command dispatched from the Named Pipe server thread to `DaemonEngine`.
pub struct PipeCommand {
    pub envelope: IpcEnvelope<IpcRequest>,
    pub reply_tx: SyncSender<IpcEnvelope<IpcResponse>>,
}

/// Optional callback invoked whenever a new IPC command is enqueued (e.g., to wake a Win32 message loop).
pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

/// Running Named Pipe server handle. Dropping it gracefully wakes and joins the pipe thread.
pub struct PipeServerHandle {
    pipe_name: String,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl PipeServerHandle {
    /// Starts a native Win32 Named Pipe server listening on `pipe_name` (supports custom names for tests).
    ///
    /// Guarantees the underlying named pipe instance is created *before* returning, preventing
    /// startup connection races in clients and automated tests.
    pub fn start(
        pipe_name: impl Into<String>,
        wake_cb: Option<WakeCallback>,
    ) -> Result<(Self, Receiver<PipeCommand>), String> {
        let pipe_name = pipe_name.into();
        let initial_handle = create_secured_pipe_instance(&pipe_name)?;
        let (cmd_tx, cmd_rx) = mpsc::channel::<PipeCommand>();
        let shutdown = Arc::new(AtomicBool::new(false));

        let thread_shutdown = Arc::clone(&shutdown);
        let thread_pipe_name = pipe_name.clone();
        let send_handle = SendHandle(initial_handle);

        let join = thread::Builder::new()
            .name("rwe-ipc-pipe".to_string())
            .spawn(move || {
                pipe_server_loop(
                    send_handle,
                    thread_pipe_name,
                    cmd_tx,
                    thread_shutdown,
                    wake_cb,
                );
            })
            .map_err(|e| format!("failed to spawn IPC pipe thread: {e}"))?;

        Ok((
            Self {
                pipe_name,
                shutdown,
                join: Some(join),
            },
            cmd_rx,
        ))
    }

    /// Signals the pipe server thread to stop, unblocks `ConnectNamedPipe`, and joins cleanly.
    pub fn shutdown(&mut self) {
        if self.shutdown.swap(true, Ordering::SeqCst) {
            // Already signaled; still join if needed.
        }
        // Unblock a waiting `ConnectNamedPipe` by opening & closing a local dummy client handle.
        wake_pipe_listener(&self.pipe_name);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PipeServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct SendHandle(HANDLE);

// SAFETY: Ownership of the Win32 pipe `HANDLE` is transferred exclusively to the server thread.
unsafe impl Send for SendHandle {}

fn pipe_server_loop(
    initial: SendHandle,
    pipe_name: String,
    cmd_tx: Sender<PipeCommand>,
    shutdown: Arc<AtomicBool>,
    wake_cb: Option<WakeCallback>,
) {
    let pipe_handle = initial.0;
    tracing::info!(pipe = %pipe_name, "Win32 Named Pipe IPC server listening");

    while !shutdown.load(Ordering::SeqCst) {
        // SAFETY: `pipe_handle` is a valid server-side named pipe handle.
        let connect_res = unsafe { connect_named_pipe_sync(pipe_handle) };
        let connected = match connect_res {
            Ok(()) => true,
            Err(err) => {
                let code = WIN32_ERROR((err.code().0 & 0xFFFF) as u32);
                if code == ERROR_PIPE_CONNECTED {
                    true
                } else {
                    if !shutdown.load(Ordering::SeqCst) {
                        tracing::warn!(pipe = %pipe_name, error = %err, "ConnectNamedPipe failed");
                    }
                    false
                }
            }
        };

        if shutdown.load(Ordering::SeqCst) {
            if connected {
                // SAFETY: Valid connected pipe handle.
                let _ = unsafe { DisconnectNamedPipe(pipe_handle) };
            }
            break;
        }

        if connected {
            serve_client_connection(pipe_handle, &cmd_tx, &shutdown, wake_cb.as_ref());
            // SAFETY: Flush any remaining bytes and detach client before reusing the pipe instance.
            let _ = unsafe { FlushFileBuffers(pipe_handle) };
            let _ = unsafe { DisconnectNamedPipe(pipe_handle) };
        }
    }

    if !pipe_handle.is_invalid() && pipe_handle != INVALID_HANDLE_VALUE {
        // SAFETY: Owned exclusively by this server loop.
        let _ = unsafe { CloseHandle(pipe_handle) };
    }
    tracing::debug!(pipe = %pipe_name, "Win32 Named Pipe IPC server stopped");
}

fn serve_client_connection(
    pipe_handle: HANDLE,
    cmd_tx: &Sender<PipeCommand>,
    shutdown: &AtomicBool,
    wake_cb: Option<&WakeCallback>,
) {
    // SAFETY: `pipe_handle` remains owned by `pipe_server_loop`; `ManuallyDrop` ensures it is NOT closed here.
    let mut stream = ManuallyDrop::new(unsafe { File::from_raw_handle(pipe_handle.0) });

    while !shutdown.load(Ordering::SeqCst) {
        if !wait_for_pipe_data(pipe_handle, CLIENT_FRAME_WAIT_TIMEOUT, shutdown) {
            break;
        }
        let envelope: IpcEnvelope<IpcRequest> = match read_frame(&mut *stream) {
            Ok(env) => env,
            Err(rwe_core::CoreError::Io(io_err))
                if matches!(
                    io_err.kind(),
                    io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe
                ) =>
            {
                // Normal client disconnect after finishing its request(s).
                break;
            }
            Err(err) => {
                tracing::debug!(error = %err, "IPC client frame error");
                let err_env = IpcEnvelope::new(
                    0,
                    IpcResponse::Error {
                        code: "invalid_frame".into(),
                        message: err.to_string(),
                    },
                );
                let _ = write_frame(&mut *stream, &err_env);
                break;
            }
        };

        let req_id = envelope.request_id;
        let is_shutdown_req = matches!(envelope.payload, IpcRequest::ShutdownDaemon);
        let (reply_tx, reply_rx) = mpsc::sync_channel::<IpcEnvelope<IpcResponse>>(1);

        if cmd_tx
            .send(PipeCommand {
                envelope,
                reply_tx,
            })
            .is_err()
        {
            let err_env = IpcEnvelope::new(
                req_id,
                IpcResponse::Error {
                    code: "daemon_shutting_down".into(),
                    message: "daemon engine is shutting down".into(),
                },
            );
            let _ = write_frame(&mut *stream, &err_env);
            break;
        }

        if let Some(wake) = wake_cb {
            wake();
        }

        let response = match reply_rx.recv_timeout(Duration::from_secs(15)) {
            Ok(resp) => resp,
            Err(_) => IpcEnvelope::new(
                req_id,
                IpcResponse::Error {
                    code: "timeout".into(),
                    message: "daemon engine timed out handling IPC request".into(),
                },
            ),
        };

        if let Err(err) = write_frame(&mut *stream, &response) {
            tracing::debug!(error = %err, "failed to write IPC response frame");
            break;
        }

        if is_shutdown_req {
            break;
        }
    }
}

/// Polls `PeekNamedPipe` with a bounded timeout so stalled IPC clients cannot pin the pipe thread forever.
fn wait_for_pipe_data(handle: HANDLE, timeout: Duration, shutdown: &AtomicBool) -> bool {
    windows_core::link!("kernel32.dll" "system" fn PeekNamedPipe(
        hnamedpipe: HANDLE,
        lpbuffer: *mut core::ffi::c_void,
        nbuffersize: u32,
        lpbytesread: *mut u32,
        lptotalbytesavail: *mut u32,
        lpbytesleftthismessage: *mut u32
    ) -> BOOL);

    let deadline = Instant::now() + timeout;
    while !shutdown.load(Ordering::SeqCst) && Instant::now() < deadline {
        let mut avail = 0u32;
        let ok = unsafe {
            PeekNamedPipe(
                handle,
                core::ptr::null_mut(),
                0,
                core::ptr::null_mut(),
                &mut avail,
                core::ptr::null_mut(),
            )
        };
        if !ok.as_bool() {
            return false;
        }
        if avail > 0 {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
}

// ============================================================================
// Per-User DACL Security Descriptor & Pipe Creation
// ============================================================================

struct OwnedSecurityDescriptor(PSECURITY_DESCRIPTOR);

impl Drop for OwnedSecurityDescriptor {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: Allocated by `ConvertStringSecurityDescriptorToSecurityDescriptorW`.
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0.0)));
            }
        }
    }
}

fn current_user_sid_string() -> Result<String, String> {
    let mut token = HANDLE::default();
    // SAFETY: `GetCurrentProcess()` returns a pseudo-handle that does not need to be closed.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .map_err(|e| format!("OpenProcessToken failed: {e}"))?;

    let token_guard = OwnedHandle(token);

    let mut needed = 0u32;
    // SAFETY: Querying required buffer length with `None` buffer is standard Win32 usage.
    let _ = unsafe { GetTokenInformation(token_guard.0, TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        return Err("GetTokenInformation(TokenUser) returned zero length".into());
    }

    let mut buf = vec![0u8; needed as usize];
    // SAFETY: `buf` is allocated with `needed` bytes.
    unsafe {
        GetTokenInformation(
            token_guard.0,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    }
    .map_err(|e| format!("GetTokenInformation(TokenUser) failed: {e}"))?;

    // SAFETY: `buf` holds a valid `TOKEN_USER` structure written by `GetTokenInformation`.
    let token_user = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
    let mut sid_pwstr = PWSTR::null();
    // SAFETY: `token_user.User.Sid` points inside `buf` which stays alive for this call.
    unsafe { ConvertSidToStringSidW(token_user.User.Sid, &mut sid_pwstr) }
        .map_err(|e| format!("ConvertSidToStringSidW failed: {e}"))?;

    // SAFETY: `sid_pwstr` is a valid null-terminated UTF-16 string allocated by `ConvertSidToStringSidW`.
    let sid_str = unsafe { sid_pwstr.to_string() }
        .map_err(|e| format!("invalid UTF-16 SID string: {e}"))?;
    // SAFETY: Must be freed with `LocalFree` per MSDN.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(sid_pwstr.0.cast())));
    }

    Ok(sid_str)
}

fn build_per_user_security_descriptor() -> Result<OwnedSecurityDescriptor, String> {
    let sid = current_user_sid_string()?;
    // Protected DACL: Generic All strictly for the current logon user SID only (denies Everyone/Network).
    let sddl = format!("D:P(A;;GA;;;{sid})");
    let sddl_w = to_wide_null(&sddl);

    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `sddl_w` is valid null-terminated UTF-16 SDDL.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
    }
    .map_err(|e| format!("ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {e}"))?;

    Ok(OwnedSecurityDescriptor(sd))
}

fn create_secured_pipe_instance(pipe_name: &str) -> Result<HANDLE, String> {
    let owned_sd = build_per_user_security_descriptor()?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: owned_sd.0.0,
        bInheritHandle: FALSE,
    };

    let pipe_w = to_wide_null(pipe_name);
    let open_mode = FILE_FLAGS_AND_ATTRIBUTES(
        PIPE_ACCESS_DUPLEX.0 | FILE_FLAG_FIRST_PIPE_INSTANCE_RAW,
    );
    // SAFETY: `pipe_w` is null-terminated UTF-16 and `sa` points to `owned_sd` which outlives the call.
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(pipe_w.as_ptr()),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            PIPE_BUFFER_BYTES,
            PIPE_BUFFER_BYTES,
            PIPE_DEFAULT_TIMEOUT_MS,
            Some(&sa),
        )
    };

    if handle.is_invalid() || handle == INVALID_HANDLE_VALUE {
        let err = windows_core::Error::from_thread();
        return Err(format!("CreateNamedPipeW(`{pipe_name}`) failed: {err}"));
    }

    Ok(handle)
}

fn wake_pipe_listener(pipe_name: &str) {
    let pipe_w = to_wide_null(pipe_name);
    // SAFETY: Best-effort dummy open/close to release a thread blocked inside `ConnectNamedPipe`.
    if let Ok(handle) = unsafe {
        CreateFileW(
            PCWSTR(pipe_w.as_ptr()),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
        && !handle.is_invalid() && handle != INVALID_HANDLE_VALUE {
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
}

// ============================================================================
// Client Helper (used by single-instance OpenUi forwarder & tests)
// ============================================================================

/// Sends a single framed IPC request to `pipe_name` and returns the decoded response.
pub fn send_pipe_request(
    pipe_name: &str,
    request_id: u64,
    request: IpcRequest,
    timeout_ms: u32,
) -> Result<IpcEnvelope<IpcResponse>, String> {
    let handle = connect_pipe_client(pipe_name, timeout_ms)?;
    // SAFETY: `handle` is exclusively owned and closed automatically when `file` drops.
    let mut file = unsafe { File::from_raw_handle(handle.0) };

    let env = IpcEnvelope::new(request_id, request);
    write_frame(&mut file, &env).map_err(|e| format!("write_frame failed: {e}"))?;
    read_frame(&mut file).map_err(|e| format!("read_frame failed: {e}"))
}

fn connect_pipe_client(pipe_name: &str, timeout_ms: u32) -> Result<HANDLE, String> {
    let wide = to_wide_null(pipe_name);
    let deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms));

    loop {
        // SAFETY: `wide` is null-terminated UTF-16.
        let res = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        };

        match res {
            Ok(h) if !h.is_invalid() && h != INVALID_HANDLE_VALUE => return Ok(h),
            Ok(_) => return Err(format!("CreateFileW(`{pipe_name}`) returned invalid handle")),
            Err(err) => {
                let code = WIN32_ERROR((err.code().0 & 0xFFFF) as u32);
                if code == ERROR_FILE_NOT_FOUND {
                    return Err(format!("named pipe `{pipe_name}` not found"));
                }
                if code == ERROR_PIPE_BUSY {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(format!(
                            "timed out waiting for busy named pipe `{pipe_name}`"
                        ));
                    }
                    let wait_ms = deadline.duration_since(now).as_millis().min(250) as u32;
                    // SAFETY: `wide` is valid null-terminated UTF-16.
                    let _ = unsafe { WaitNamedPipeW(PCWSTR(wide.as_ptr()), wait_ms.max(25)) };
                    continue;
                }
                return Err(format!("CreateFileW(`{pipe_name}`) failed: {err}"));
            }
        }
    }
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && self.0 != INVALID_HANDLE_VALUE {
            // SAFETY: Handle owned exclusively by `OwnedHandle`.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_user_security_descriptor_builds_cleanly() {
        let sid = current_user_sid_string().expect("current user SID should resolve");
        assert!(sid.starts_with("S-1-"), "unexpected SID format: {sid}");
        let sd = build_per_user_security_descriptor().expect("SDDL should compile");
        assert!(!sd.0.0.is_null());
    }

    #[test]
    fn named_pipe_ping_round_trip_and_clean_shutdown() {
        let pipe_name = format!(r"\\.\pipe\rwe-test-pipe-{}", uuid::Uuid::new_v4());
        let (mut server, cmd_rx) =
            PipeServerHandle::start(&pipe_name, None).expect("pipe server should start");

        let handler = thread::spawn(move || {
            if let Ok(cmd) = cmd_rx.recv_timeout(Duration::from_secs(3)) {
                assert_eq!(cmd.envelope.payload, IpcRequest::Ping);
                let _ = cmd.reply_tx.send(IpcEnvelope::new(
                    cmd.envelope.request_id,
                    IpcResponse::Pong {
                        daemon_pid: std::process::id(),
                        version: "0.1.0-test".into(),
                        protocol_version: rwe_core::PROTOCOL_VERSION,
                    },
                ));
            }
        });

        let resp = send_pipe_request(&pipe_name, 77, IpcRequest::Ping, 2_000)
            .expect("client ping should succeed");
        assert_eq!(resp.request_id, 77);
        match resp.payload {
            IpcResponse::Pong {
                daemon_pid,
                protocol_version,
                ..
            } => {
                assert_eq!(daemon_pid, std::process::id());
                assert_eq!(protocol_version, rwe_core::PROTOCOL_VERSION);
            }
            other => panic!("unexpected response: {other:?}"),
        }

        handler.join().unwrap();
        server.shutdown();
    }
}
