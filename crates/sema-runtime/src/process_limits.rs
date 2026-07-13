//! Shared bounds and lifecycle handling for foreign workers and one-shot children.

use std::collections::VecDeque;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

// Keep bridge frames aligned with json::DEFAULT_LIMITS; the workers independently
// enforce structural limits before decoding and before emitting a response.
pub(crate) const DEFAULT_WORKER_LIMITS: WorkerLimits = WorkerLimits {
    request_bytes: 8 * 1024 * 1024,
    response_bytes: 8 * 1024 * 1024,
    stderr_bytes: 64 * 1024,
    timeout: Duration::from_secs(120),
};

pub(crate) const DEFAULT_COMMAND_LIMITS: CommandLimits = CommandLimits {
    stdout_bytes: 8 * 1024 * 1024,
    stderr_bytes: 8 * 1024 * 1024,
    timeout: Duration::from_secs(30),
};

#[derive(Clone, Copy)]
pub(crate) struct WorkerLimits {
    pub request_bytes: usize,
    pub response_bytes: usize,
    pub stderr_bytes: usize,
    pub timeout: Duration,
}

#[derive(Clone, Copy)]
pub(crate) struct CommandLimits {
    pub stdout_bytes: usize,
    pub stderr_bytes: usize,
    pub timeout: Duration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OutputStream {
    Stdout,
    Stderr,
}

impl fmt::Display for OutputStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ChildErrorKind {
    Spawn,
    RequestTooLarge,
    ResponseTooLarge,
    MissingNewline,
    Timeout,
    MemoryTooLarge,
    OutputTooLarge(OutputStream),
    Closed,
    Io,
    Protocol,
    Remote,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ChildError {
    pub kind: ChildErrorKind,
    detail: String,
}

impl ChildError {
    fn new(kind: ChildErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }

    pub(crate) fn protocol(detail: impl Into<String>) -> Self {
        Self::new(ChildErrorKind::Protocol, detail)
    }

    pub(crate) fn remote(detail: impl Into<String>) -> Self {
        Self::new(ChildErrorKind::Remote, detail)
    }

    pub(crate) fn bridge_class(&self, remote_class: &'static str) -> &'static str {
        match self.kind {
            ChildErrorKind::RequestTooLarge => "BridgeRequestTooLarge",
            ChildErrorKind::ResponseTooLarge => "BridgeResponseTooLarge",
            ChildErrorKind::Timeout => "BridgeTimeout",
            ChildErrorKind::MemoryTooLarge => "BridgeMemoryLimit",
            ChildErrorKind::MissingNewline | ChildErrorKind::Protocol => "BridgeProtocolError",
            ChildErrorKind::Closed => "BridgeClosed",
            ChildErrorKind::Remote => remote_class,
            ChildErrorKind::Spawn | ChildErrorKind::Io => "BridgeIoError",
            ChildErrorKind::OutputTooLarge(_) => "BridgeOutputTooLarge",
        }
    }

    pub(crate) fn is_terminal(&self) -> bool {
        !matches!(
            self.kind,
            ChildErrorKind::RequestTooLarge | ChildErrorKind::Remote
        )
    }

    fn with_stderr(mut self, stderr: &CappedLog) -> Self {
        if !stderr.bytes.is_empty() {
            self.detail.push_str("; worker stderr: ");
            self.detail.push_str(&stderr.render());
        }
        self
    }
}

impl fmt::Display for ChildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail)
    }
}

#[derive(Default)]
struct CappedLog {
    bytes: VecDeque<u8>,
    total_bytes: usize,
    limit_bytes: usize,
}

impl CappedLog {
    fn new(limit_bytes: usize) -> Self {
        Self {
            limit_bytes,
            ..Self::default()
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        self.total_bytes = self.total_bytes.saturating_add(chunk.len());
        if self.limit_bytes == 0 {
            return;
        }
        if chunk.len() >= self.limit_bytes {
            self.bytes.clear();
            self.bytes.extend(&chunk[chunk.len() - self.limit_bytes..]);
            return;
        }
        while self.bytes.len() + chunk.len() > self.limit_bytes {
            self.bytes.pop_front();
        }
        self.bytes.extend(chunk);
    }

    fn render(&self) -> String {
        let bytes: Vec<u8> = self.bytes.iter().copied().collect();
        let text = String::from_utf8_lossy(&bytes);
        if self.total_bytes > self.bytes.len() {
            format!(
                "[truncated, kept final {} of {} bytes] {text}",
                self.bytes.len(),
                self.total_bytes
            )
        } else {
            text.into_owned()
        }
    }
}

/// A persistent child that exchanges exactly one bounded newline-delimited frame
/// per request while stderr is drained concurrently into a capped diagnostic tail.
pub(crate) struct FramedChild {
    child: Child,
    write_requests: Option<SyncSender<Vec<u8>>>,
    write_results: Receiver<Result<(), ChildError>>,
    read_requests: Option<SyncSender<()>>,
    responses: Receiver<Result<String, ChildError>>,
    stdin_thread: Option<JoinHandle<()>>,
    stdout_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
    stderr: Arc<Mutex<CappedLog>>,
    limits: WorkerLimits,
    label: String,
    stopped: bool,
}

impl FramedChild {
    pub(crate) fn spawn(
        root: &std::path::Path,
        program: &str,
        args: &[String],
        label: &str,
        limits: WorkerLimits,
    ) -> Result<Self, ChildError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        isolate_process_group(&mut command);
        let mut child = command.spawn().map_err(|error| {
            ChildError::new(
                ChildErrorKind::Spawn,
                format!("spawn {label} ({program}): {error}"),
            )
        })?;
        let stdin = match child.stdin.take() {
            Some(stdin) => stdin,
            None => return Err(cleanup_spawn(&mut child, label, "stdin")),
        };
        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => return Err(cleanup_spawn(&mut child, label, "stdout")),
        };
        let stderr = match child.stderr.take() {
            Some(stderr) => stderr,
            None => return Err(cleanup_spawn(&mut child, label, "stderr")),
        };

        let (write_request_tx, write_request_rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let (write_result_tx, write_result_rx) = mpsc::sync_channel(1);
        let writer_label = label.to_string();
        let stdin_thread = match thread::Builder::new()
            .name(format!("sema-{label}-stdin"))
            .spawn(move || {
                let mut stdin = stdin;
                while let Ok(request) = write_request_rx.recv() {
                    let result = stdin
                        .write_all(&request)
                        .and_then(|()| stdin.write_all(b"\n"))
                        .and_then(|()| stdin.flush())
                        .map_err(|error| {
                            ChildError::new(
                                ChildErrorKind::Io,
                                format!("write {writer_label} request: {error}"),
                            )
                        });
                    let terminal = result.is_err();
                    if write_result_tx.send(result).is_err() || terminal {
                        break;
                    }
                }
            }) {
            Ok(handle) => handle,
            Err(error) => {
                terminate(&mut child);
                return Err(ChildError::new(
                    ChildErrorKind::Spawn,
                    format!("spawn {label} stdin writer: {error}"),
                ));
            }
        };

        let (read_request_tx, read_request_rx) = mpsc::sync_channel(1);
        let (response_tx, response_rx) = mpsc::sync_channel(1);
        let response_bytes = limits.response_bytes;
        let stdout_thread = match thread::Builder::new()
            .name(format!("sema-{label}-stdout"))
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                while read_request_rx.recv().is_ok() {
                    let response = read_bounded_line(&mut reader, response_bytes);
                    let terminal = response.is_err();
                    if response_tx.send(response).is_err() || terminal {
                        break;
                    }
                }
            }) {
            Ok(handle) => handle,
            Err(error) => {
                drop(write_request_tx);
                terminate(&mut child);
                let _ = stdin_thread.join();
                return Err(ChildError::new(
                    ChildErrorKind::Spawn,
                    format!("spawn {label} stdout reader: {error}"),
                ));
            }
        };

        let stderr_log = Arc::new(Mutex::new(CappedLog::new(limits.stderr_bytes)));
        let thread_log = Arc::clone(&stderr_log);
        let stderr_thread = match thread::Builder::new()
            .name(format!("sema-{label}-stderr"))
            .spawn(move || drain_capped(stderr, &thread_log))
        {
            Ok(handle) => handle,
            Err(error) => {
                drop(write_request_tx);
                drop(read_request_tx);
                terminate(&mut child);
                let _ = stdin_thread.join();
                let _ = stdout_thread.join();
                return Err(ChildError::new(
                    ChildErrorKind::Spawn,
                    format!("spawn {label} stderr reader: {error}"),
                ));
            }
        };

        Ok(Self {
            child,
            write_requests: Some(write_request_tx),
            write_results: write_result_rx,
            read_requests: Some(read_request_tx),
            responses: response_rx,
            stdin_thread: Some(stdin_thread),
            stdout_thread: Some(stdout_thread),
            stderr_thread: Some(stderr_thread),
            stderr: stderr_log,
            limits,
            label: label.to_string(),
            stopped: false,
        })
    }

    pub(crate) fn request(&mut self, request: &str) -> Result<String, ChildError> {
        if request.len() > self.limits.request_bytes {
            return Err(ChildError::new(
                ChildErrorKind::RequestTooLarge,
                format!(
                    "{} request is {} bytes; limit is {} bytes",
                    self.label,
                    request.len(),
                    self.limits.request_bytes
                ),
            ));
        }
        if request.as_bytes().contains(&b'\n') || request.as_bytes().contains(&b'\r') {
            return Err(ChildError::protocol(format!(
                "{} request contains a raw line break",
                self.label
            )));
        }
        if self.stopped {
            return Err(ChildError::new(
                ChildErrorKind::Closed,
                format!("{} worker is closed", self.label),
            ));
        }
        let deadline = Instant::now()
            .checked_add(self.limits.timeout)
            .unwrap_or_else(Instant::now);
        if self
            .write_requests
            .as_ref()
            .expect("live worker has a write queue")
            .try_send(request.as_bytes().to_vec())
            .is_err()
        {
            return Err(self.abort(ChildError::new(
                ChildErrorKind::Closed,
                format!("{} request writer is unavailable", self.label),
            )));
        }
        match self
            .write_results
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(self.abort(error)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let error = self.request_timeout();
                return Err(self.abort(error));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(self.abort(ChildError::new(
                    ChildErrorKind::Closed,
                    format!("{} request writer disconnected", self.label),
                )))
            }
        }
        if self
            .read_requests
            .as_ref()
            .expect("live worker has a read trigger")
            .try_send(())
            .is_err()
        {
            return Err(self.abort(ChildError::new(
                ChildErrorKind::Closed,
                format!("{} response reader closed", self.label),
            )));
        }
        match self
            .responses
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(error)) => Err(self.abort(error)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let error = self.request_timeout();
                Err(self.abort(error))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(self.abort(ChildError::new(
                ChildErrorKind::Closed,
                format!("{} response reader disconnected", self.label),
            ))),
        }
    }

    pub(crate) fn abort(&mut self, error: ChildError) -> ChildError {
        self.stop();
        let stderr = lock_log(&self.stderr);
        error.with_stderr(&stderr)
    }

    fn request_timeout(&self) -> ChildError {
        ChildError::new(
            ChildErrorKind::Timeout,
            format!(
                "{} request exceeded {} ms",
                self.label,
                self.limits.timeout.as_millis()
            ),
        )
    }

    fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        self.write_requests.take();
        self.read_requests.take();
        terminate(&mut self.child);
        if let Some(handle) = self.stdin_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stdout_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for FramedChild {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug)]
pub(crate) struct BoundedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Run a one-shot child with independent output caps and a hard wall deadline.
pub(crate) fn run_bounded(
    command: &mut Command,
    label: &str,
    limits: CommandLimits,
) -> Result<BoundedOutput, ChildError> {
    run_bounded_inner(command, label, limits, None, true, None)
}

/// Run a one-shot child with one exact bounded stdin payload, independent
/// output caps, a process group, and a hard wall deadline.
pub(crate) fn run_bounded_with_input(
    command: &mut Command,
    label: &str,
    limits: CommandLimits,
    input: Vec<u8>,
) -> Result<BoundedOutput, ChildError> {
    run_bounded_inner(command, label, limits, Some(input), true, None)
}

/// Run a child whose caller-provided `pre_exec` installs its process group.
pub(crate) fn run_bounded_preconfigured(
    command: &mut Command,
    label: &str,
    limits: CommandLimits,
    input: Option<Vec<u8>>,
    memory_bytes: Option<u64>,
) -> Result<BoundedOutput, ChildError> {
    run_bounded_inner(command, label, limits, input, false, memory_bytes)
}

fn run_bounded_inner(
    command: &mut Command,
    label: &str,
    limits: CommandLimits,
    input: Option<Vec<u8>>,
    configure_process_group: bool,
    memory_bytes: Option<u64>,
) -> Result<BoundedOutput, ChildError> {
    if configure_process_group {
        isolate_process_group(command);
    }
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            ChildError::new(ChildErrorKind::Spawn, format!("spawn {label}: {error}"))
        })?;
    let (error_tx, error_rx) = mpsc::sync_channel(3);
    let mut stdin_thread = match input {
        Some(input) => {
            let stdin = match child.stdin.take() {
                Some(stdin) => stdin,
                None => return Err(cleanup_spawn(&mut child, label, "stdin")),
            };
            match capture_input_thread(stdin, input, error_tx.clone(), label) {
                Ok(handle) => Some(handle),
                Err(error) => {
                    terminate(&mut child);
                    return Err(error);
                }
            }
        }
        None => None,
    };
    let stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            let error = cleanup_spawn(&mut child, label, "stdout");
            let _ = join_input(&mut stdin_thread, label);
            return Err(error);
        }
    };
    let stderr = match child.stderr.take() {
        Some(stderr) => stderr,
        None => {
            let error = cleanup_spawn(&mut child, label, "stderr");
            let _ = join_input(&mut stdin_thread, label);
            return Err(error);
        }
    };
    let stdout_thread = match capture_thread(
        stdout,
        OutputStream::Stdout,
        limits.stdout_bytes,
        error_tx.clone(),
        label,
    ) {
        Ok(handle) => handle,
        Err(error) => {
            terminate(&mut child);
            let _ = join_input(&mut stdin_thread, label);
            return Err(error);
        }
    };
    let stderr_thread = match capture_thread(
        stderr,
        OutputStream::Stderr,
        limits.stderr_bytes,
        error_tx,
        label,
    ) {
        Ok(handle) => handle,
        Err(error) => {
            terminate(&mut child);
            let _ = join_input(&mut stdin_thread, label);
            let _ = stdout_thread.join();
            return Err(error);
        }
    };
    let deadline = Instant::now()
        .checked_add(limits.timeout)
        .unwrap_or_else(Instant::now);

    let status = loop {
        match error_rx.try_recv() {
            Ok(error) => {
                terminate(&mut child);
                let _ = join_input(&mut stdin_thread, label);
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(error);
            }
            Err(TryRecvError::Disconnected | TryRecvError::Empty) => {}
        }
        if let Some(limit) = memory_bytes {
            if child_group_resident_bytes(child.id()).is_some_and(|bytes| bytes > limit) {
                terminate(&mut child);
                let _ = join_input(&mut stdin_thread, label);
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(ChildError::new(
                    ChildErrorKind::MemoryTooLarge,
                    format!("{label} exceeded the {limit}-byte resident-memory limit"),
                ));
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                terminate(&mut child);
                let _ = join_input(&mut stdin_thread, label);
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(ChildError::new(
                    ChildErrorKind::Io,
                    format!("poll {label}: {error}"),
                ));
            }
        }
        if Instant::now() >= deadline {
            terminate(&mut child);
            let _ = join_input(&mut stdin_thread, label);
            let _ = stdout_thread.join();
            let _ = stderr_thread.join();
            return Err(ChildError::new(
                ChildErrorKind::Timeout,
                format!("{label} exceeded {} ms", limits.timeout.as_millis()),
            ));
        }
        thread::sleep(Duration::from_millis(5));
    };
    kill_process_group(&child);
    let input = join_input(&mut stdin_thread, label);
    let stdout = join_capture(stdout_thread, label, OutputStream::Stdout);
    let stderr = join_capture(stderr_thread, label, OutputStream::Stderr);
    input?;
    Ok(BoundedOutput {
        status,
        stdout: stdout?,
        stderr: stderr?,
    })
}

#[cfg(target_os = "macos")]
fn child_group_resident_bytes(pid: u32) -> Option<u64> {
    const MAX_GROUP_PROCESSES: usize = 64;

    let mut pids = [0 as libc::pid_t; MAX_GROUP_PROCESSES];
    let count = unsafe {
        libc::proc_listpgrppids(
            pid as libc::pid_t,
            pids.as_mut_ptr().cast(),
            std::mem::size_of_val(&pids) as libc::c_int,
        )
    };
    if count < 0 || count as usize >= pids.len() {
        return Some(u64::MAX);
    }
    let mut total = 0_u64;
    for process in pids.into_iter().take(count as usize).filter(|pid| *pid > 0) {
        total = total.saturating_add(process_resident_bytes(process).unwrap_or_default());
    }
    Some(total)
}

#[cfg(target_os = "macos")]
fn process_resident_bytes(pid: libc::pid_t) -> Option<u64> {
    let mut usage: libc::rusage_info_v0 = unsafe { std::mem::zeroed() };
    let result = unsafe {
        libc::proc_pid_rusage(
            pid,
            libc::RUSAGE_INFO_V0,
            &mut usage as *mut _ as *mut libc::rusage_info_t,
        )
    };
    (result == 0).then_some(usage.ri_phys_footprint.max(usage.ri_resident_size))
}

#[cfg(not(target_os = "macos"))]
fn child_group_resident_bytes(_pid: u32) -> Option<u64> {
    None
}

fn capture_input_thread(
    mut stdin: std::process::ChildStdin,
    input: Vec<u8>,
    errors: SyncSender<ChildError>,
    label: &str,
) -> Result<JoinHandle<Result<(), ChildError>>, ChildError> {
    let writer_label = label.to_string();
    let spawn_label = writer_label.clone();
    thread::Builder::new()
        .name("sema-child-stdin".into())
        .spawn(move || {
            stdin
                .write_all(&input)
                .and_then(|()| stdin.flush())
                .map_err(|error| {
                    let failure = ChildError::new(
                        ChildErrorKind::Io,
                        format!("write {writer_label} stdin: {error}"),
                    );
                    let _ = errors.try_send(failure.clone());
                    failure
                })
        })
        .map_err(|error| {
            ChildError::new(
                ChildErrorKind::Spawn,
                format!("spawn {spawn_label} stdin writer: {error}"),
            )
        })
}

fn join_input(
    handle: &mut Option<JoinHandle<Result<(), ChildError>>>,
    label: &str,
) -> Result<(), ChildError> {
    match handle.take() {
        Some(handle) => handle.join().map_err(|_| {
            ChildError::new(ChildErrorKind::Io, format!("{label} stdin writer panicked"))
        })?,
        None => Ok(()),
    }
}

fn read_bounded_line(reader: &mut impl BufRead, limit: usize) -> Result<String, ChildError> {
    let mut response = Vec::new();
    loop {
        let available = reader.fill_buf().map_err(|error| {
            ChildError::new(ChildErrorKind::Io, format!("read worker response: {error}"))
        })?;
        if available.is_empty() {
            return Err(ChildError::new(
                if response.is_empty() {
                    ChildErrorKind::Closed
                } else {
                    ChildErrorKind::MissingNewline
                },
                if response.is_empty() {
                    "worker closed before a response".to_string()
                } else {
                    format!(
                        "worker response ended without a newline after {} bytes",
                        response.len()
                    )
                },
            ));
        }
        if let Some(newline) = available.iter().position(|byte| *byte == b'\n') {
            if response.len().saturating_add(newline) > limit {
                return Err(response_too_large(response.len() + newline, limit));
            }
            response.extend_from_slice(&available[..newline]);
            reader.consume(newline + 1);
            if response.last() == Some(&b'\r') {
                response.pop();
            }
            return String::from_utf8(response).map_err(|error| {
                ChildError::new(
                    ChildErrorKind::Protocol,
                    format!("worker response is not UTF-8: {error}"),
                )
            });
        }
        if response.len().saturating_add(available.len()) > limit {
            return Err(response_too_large(
                response.len().saturating_add(available.len()),
                limit,
            ));
        }
        response.extend_from_slice(available);
        let consumed = available.len();
        reader.consume(consumed);
    }
}

fn response_too_large(observed: usize, limit: usize) -> ChildError {
    ChildError::new(
        ChildErrorKind::ResponseTooLarge,
        format!("worker response exceeded {limit} bytes (observed at least {observed})"),
    )
}

fn drain_capped(mut stderr: std::process::ChildStderr, log: &Arc<Mutex<CappedLog>>) {
    let mut chunk = [0u8; 8192];
    loop {
        match stderr.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(count) => lock_log(log).push(&chunk[..count]),
        }
    }
}

fn lock_log(log: &Arc<Mutex<CappedLog>>) -> std::sync::MutexGuard<'_, CappedLog> {
    match log.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn capture_thread<R: Read + Send + 'static>(
    mut reader: R,
    stream: OutputStream,
    limit: usize,
    errors: SyncSender<ChildError>,
    label: &str,
) -> Result<JoinHandle<Result<Vec<u8>, ChildError>>, ChildError> {
    thread::Builder::new()
        .name(format!("sema-child-{stream}"))
        .spawn(move || {
            let mut output = Vec::with_capacity(limit.min(8192));
            let mut chunk = [0u8; 8192];
            loop {
                let count = match reader.read(&mut chunk) {
                    Ok(0) => return Ok(output),
                    Ok(count) => count,
                    Err(error) => {
                        let failure = ChildError::new(
                            ChildErrorKind::Io,
                            format!("read child {stream}: {error}"),
                        );
                        let _ = errors.try_send(failure.clone());
                        return Err(failure);
                    }
                };
                if output.len().saturating_add(count) > limit {
                    let failure = ChildError::new(
                        ChildErrorKind::OutputTooLarge(stream),
                        format!("child {stream} exceeded {limit} bytes"),
                    );
                    let _ = errors.try_send(failure.clone());
                    return Err(failure);
                }
                output.extend_from_slice(&chunk[..count]);
            }
        })
        .map_err(|error| {
            ChildError::new(
                ChildErrorKind::Spawn,
                format!("spawn {label} {stream} reader: {error}"),
            )
        })
}

fn join_capture(
    handle: JoinHandle<Result<Vec<u8>, ChildError>>,
    label: &str,
    stream: OutputStream,
) -> Result<Vec<u8>, ChildError> {
    match handle.join() {
        Ok(result) => result,
        Err(_) => Err(ChildError::new(
            ChildErrorKind::Io,
            format!("{label} {stream} reader panicked"),
        )),
    }
}

fn cleanup_spawn(child: &mut Child, label: &str, pipe: &str) -> ChildError {
    terminate(child);
    ChildError::new(
        ChildErrorKind::Spawn,
        format!("{label} did not expose piped {pipe}"),
    )
}

fn terminate(child: &mut Child) {
    kill_process_group(child);
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
fn isolate_process_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;

    command.process_group(0);
}

#[cfg(not(unix))]
fn isolate_process_group(_command: &mut Command) {}

#[cfg(unix)]
fn kill_process_group(child: &Child) {
    extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }

    // SAFETY: the child PID is an OS-issued positive process-group id created
    // above; a negative id targets only that group, and SIGKILL has no payload.
    unsafe {
        let _ = kill(-(child.id() as i32), 9);
    }
}

#[cfg(not(unix))]
fn kill_process_group(_child: &Child) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn python_present() -> bool {
        Command::new("python3")
            .arg("-c")
            .arg("")
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    fn python_worker(script: &str, limits: WorkerLimits) -> FramedChild {
        FramedChild::spawn(
            Path::new("."),
            "python3",
            &["-c".to_string(), script.to_string()],
            "test-python",
            limits,
        )
        .unwrap()
    }

    fn worker_limits(response_bytes: usize, timeout_ms: u64) -> WorkerLimits {
        WorkerLimits {
            request_bytes: 1024,
            response_bytes,
            stderr_bytes: 1024,
            timeout: Duration::from_millis(timeout_ms),
        }
    }

    #[test]
    fn oversized_worker_response_is_typed_and_terminates_child() {
        if !python_present() {
            return;
        }
        let script = "import sys\nfor _ in sys.stdin:\n sys.stdout.write('x' * 4096 + '\\n'); sys.stdout.flush()";
        let mut worker = python_worker(script, worker_limits(1024, 2_000));
        let error = worker.request("{}").unwrap_err();
        assert_eq!(error.kind, ChildErrorKind::ResponseTooLarge);
        assert!(worker.stopped);
        assert!(worker.child.try_wait().unwrap().is_some());
    }

    #[test]
    fn oversized_worker_request_is_rejected_before_write() {
        if !python_present() {
            return;
        }
        let script = "import sys\nfor _ in sys.stdin:\n print('{}', flush=True)";
        let mut limits = worker_limits(1024, 2_000);
        limits.request_bytes = 4;
        let mut worker = python_worker(script, limits);
        let error = worker.request("12345").unwrap_err();
        assert_eq!(error.kind, ChildErrorKind::RequestTooLarge);
        assert!(!worker.stopped);
        assert_eq!(worker.request("{}").unwrap(), "{}");
    }

    #[test]
    fn response_without_newline_is_a_protocol_error() {
        if !python_present() {
            return;
        }
        let script =
            "import sys\nfor _ in sys.stdin:\n sys.stdout.write('{}'); sys.stdout.flush(); break";
        let mut worker = python_worker(script, worker_limits(1024, 2_000));
        let error = worker.request("{}").unwrap_err();
        assert_eq!(error.kind, ChildErrorKind::MissingNewline);
        assert!(worker.child.try_wait().unwrap().is_some());
    }

    #[test]
    fn noisy_python_print_is_drained_without_deadlock_and_capped() {
        if !python_present() {
            return;
        }
        let script = "import sys\nfor _ in sys.stdin:\n print('x' * 1048576, file=sys.stderr, flush=True); print('{\"value\":42}', flush=True)";
        let mut worker = python_worker(script, worker_limits(1024, 2_000));
        assert_eq!(worker.request("{}").unwrap(), "{\"value\":42}");
        let started = Instant::now();
        while lock_log(&worker.stderr).total_bytes < 1_048_577
            && started.elapsed() < Duration::from_secs(1)
        {
            thread::yield_now();
        }
        let log = lock_log(&worker.stderr);
        assert_eq!(log.bytes.len(), 1024);
        assert!(log.total_bytes >= 1_048_577);
    }

    #[test]
    fn worker_timeout_kills_and_waits() {
        if !python_present() {
            return;
        }
        let script = "import sys,time\nfor _ in sys.stdin:\n time.sleep(5)";
        let mut worker = python_worker(script, worker_limits(1024, 50));
        let error = worker.request("{}").unwrap_err();
        assert_eq!(error.kind, ChildErrorKind::Timeout);
        assert!(worker.stopped);
        assert!(worker.child.try_wait().unwrap().is_some());
    }

    #[test]
    fn blocked_worker_stdin_is_covered_by_request_deadline() {
        if !python_present() {
            return;
        }
        let script = "import time; time.sleep(5)";
        let mut limits = worker_limits(1024, 50);
        limits.request_bytes = 2 * 1024 * 1024;
        let mut worker = python_worker(script, limits);
        let error = worker.request(&"x".repeat(1024 * 1024)).unwrap_err();
        assert_eq!(error.kind, ChildErrorKind::Timeout);
        assert!(worker.child.try_wait().unwrap().is_some());
    }

    #[test]
    fn one_shot_output_limit_is_typed() {
        if !python_present() {
            return;
        }
        let mut command = Command::new("python3");
        command.arg("-c").arg("print('x' * 4096)");
        let error = run_bounded(
            &mut command,
            "test-output-limit",
            CommandLimits {
                stdout_bytes: 1024,
                stderr_bytes: 1024,
                timeout: Duration::from_secs(2),
            },
        )
        .unwrap_err();
        assert_eq!(
            error.kind,
            ChildErrorKind::OutputTooLarge(OutputStream::Stdout)
        );
    }

    #[test]
    fn one_shot_timeout_kills_child() {
        if !python_present() {
            return;
        }
        let mut command = Command::new("python3");
        command.arg("-c").arg("import time; time.sleep(5)");
        let error = run_bounded(
            &mut command,
            "test-timeout",
            CommandLimits {
                stdout_bytes: 1024,
                stderr_bytes: 1024,
                timeout: Duration::from_millis(50),
            },
        )
        .unwrap_err();
        assert_eq!(error.kind, ChildErrorKind::Timeout);
    }

    #[test]
    fn one_shot_input_is_written_and_closed() {
        if !python_present() {
            return;
        }
        let input = vec![b'x'; 1024 * 1024];
        let mut command = Command::new("python3");
        command
            .arg("-c")
            .arg("import sys; print(len(sys.stdin.buffer.read()))");
        let output = run_bounded_inner(
            &mut command,
            "test-input",
            CommandLimits {
                stdout_bytes: 1024,
                stderr_bytes: 1024,
                timeout: Duration::from_secs(2),
            },
            Some(input),
            true,
            None,
        )
        .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, b"1048576\n");
    }

    #[test]
    fn blocked_one_shot_stdin_is_covered_by_deadline() {
        if !python_present() {
            return;
        }
        let mut command = Command::new("python3");
        command.arg("-c").arg("import time; time.sleep(5)");
        let error = run_bounded_inner(
            &mut command,
            "test-blocked-input",
            CommandLimits {
                stdout_bytes: 1024,
                stderr_bytes: 1024,
                timeout: Duration::from_millis(50),
            },
            Some(vec![b'x'; 2 * 1024 * 1024]),
            true,
            None,
        )
        .unwrap_err();
        assert_eq!(error.kind, ChildErrorKind::Timeout);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn one_shot_memory_limit_covers_process_group() {
        if !python_present() {
            return;
        }
        let mut command = Command::new("python3");
        command.arg("-c").arg(
            "import subprocess,time; subprocess.Popen(['python3','-c','import time; x=bytearray(128*1024*1024); time.sleep(5)']); time.sleep(5)",
        );
        let error = run_bounded_inner(
            &mut command,
            "test-memory",
            CommandLimits {
                stdout_bytes: 1024,
                stderr_bytes: 1024,
                timeout: Duration::from_secs(2),
            },
            None,
            true,
            Some(64 * 1024 * 1024),
        )
        .unwrap_err();
        assert_eq!(error.kind, ChildErrorKind::MemoryTooLarge);
    }

    #[cfg(unix)]
    #[test]
    fn completed_shell_cannot_leave_pipe_holding_descendants() {
        let mut command = Command::new("sh");
        command.arg("-c").arg("sleep 5 &");
        let started = Instant::now();
        let output = run_bounded(
            &mut command,
            "test-background-child",
            CommandLimits {
                stdout_bytes: 1024,
                stderr_bytes: 1024,
                timeout: Duration::from_secs(2),
            },
        )
        .unwrap();
        assert!(output.status.success());
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
