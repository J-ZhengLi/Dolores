//! Owned Windows process transport for the DSH adapter.
//! Wire identity and correlation do not grant access to any native service.
pub mod bundles;
mod wire;

use dolores_tools_command::process::{read_available, spawn_capped_stdio};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Write},
    num::NonZeroU32,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{sync_channel, SyncSender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use wire::{
    encode, valid_method, Decoder, Frame, Hello, FRAME_BYTES, HELLO_BYTES, MAX_ID, PENDING_REQUESTS,
};
pub use wire::{Limits, ServiceError};

const PIPE_PROCESS_LIMIT: NonZeroU32 = NonZeroU32::new(16).unwrap();
const QUEUED_FRAMES: usize = 128;
const QUEUED_BYTES: usize = 8 * FRAME_BYTES;
const STARTUP: Duration = Duration::from_secs(10);
const REQUEST: Duration = Duration::from_secs(5);

/// Supplied by the native installation owner. The approved runtime and
/// entrypoint must be chosen before opening a transport.
pub struct Launch {
    pub runtime: PathBuf,
    pub directory: PathBuf,
    pub entrypoint: PathBuf,
    pub capabilities: Vec<String>,
    pub required: Vec<String>,
}

#[derive(Debug)]
pub struct Exit {
    pub cleanup_complete: bool,
    pub error: Option<String>,
    pub diagnostic_bytes: u64,
}

pub struct Request {
    pub method: String,
    pub payload: Value,
    pub cancel: CancellationToken,
    reply: oneshot::Sender<Result<Value, ServiceError>>,
}

impl Request {
    pub fn respond(self, result: Result<Value, ServiceError>) -> bool {
        !self.cancel.is_cancelled() && self.reply.send(result).is_ok()
    }
}

type Reply = oneshot::Sender<Result<Value, String>>;
struct Call {
    method: String,
    payload: Value,
    cancel: CancellationToken,
    deadline: Instant,
    reply: Reply,
}

#[derive(Clone)]
pub struct Client(mpsc::Sender<Call>);

impl Client {
    pub async fn call(
        &self,
        method: &str,
        payload: Value,
        cancel: CancellationToken,
    ) -> Result<Value, String> {
        self.call_with_deadline(method, payload, cancel, REQUEST)
            .await
    }

    pub(super) async fn call_with_deadline(
        &self,
        method: &str,
        payload: Value,
        cancel: CancellationToken,
        timeout: Duration,
    ) -> Result<Value, String> {
        if !valid_method(method) {
            return Err("Invalid DSH method.".into());
        }
        if cancel.is_cancelled() {
            return Err("DSH request canceled.".into());
        }
        let (reply, receiver) = oneshot::channel();
        self.0
            .try_send(Call {
                method: method.into(),
                payload,
                cancel,
                deadline: Instant::now() + timeout,
                reply,
            })
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => "DSH outgoing request queue is full.",
                mpsc::error::TrySendError::Closed(_) => "DSH process is unavailable.",
            })?;
        receiver
            .await
            .map_err(|_| "DSH process closed with an outstanding request.")?
    }
}

/// Only this owner controls process lifetime. Cloned clients cannot keep the
/// process running after shutdown or after startup is abandoned.
pub struct Sidecar {
    client: Client,
    requests: mpsc::Receiver<Request>,
    cancel: CancellationToken,
    exit: Option<oneshot::Receiver<Exit>>,
    limits: Limits,
}

struct Startup(Option<CancellationToken>);
impl Drop for Startup {
    fn drop(&mut self) {
        if let Some(cancel) = self.0.take() {
            cancel.cancel();
        }
    }
}

impl Sidecar {
    pub async fn launch(launch: Launch, owner: CancellationToken) -> Result<Self, String> {
        if owner.is_cancelled() {
            return Err("DSH startup was canceled.".into());
        }
        if ![&launch.runtime, &launch.directory, &launch.entrypoint]
            .into_iter()
            .all(|path| path.is_absolute())
        {
            return Err("The DSH runtime, directory and entrypoint need absolute paths.".into());
        }
        let (calls, queue) = mpsc::channel(PENDING_REQUESTS);
        let (inbound, requests) = mpsc::channel(PENDING_REQUESTS);
        let (ready, started) = oneshot::channel();
        let (finished, exit) = oneshot::channel();
        let cancel = owner.child_token();
        let mut guard = Startup(Some(cancel.clone()));
        let child_cancel = cancel.clone();
        thread::Builder::new()
            .name("dolores-dsh-owner".into())
            .spawn(move || {
                let result = supervise(launch, queue, inbound, ready, &child_cancel);
                let _ = finished.send(result);
            })
            .map_err(|_| "Cannot start the DSH process supervisor.")?;
        let limits = match started.await {
            Ok(Ok(limits)) => limits,
            Ok(Err(error)) => {
                let _ = exit.await;
                return Err(error);
            }
            Err(_) => {
                let result = exit.await;
                return Err(result
                    .ok()
                    .and_then(|exit| exit.error)
                    .unwrap_or_else(|| "DSH process stopped before Hello.".into()));
            }
        };
        if cancel.is_cancelled() {
            let _ = exit.await;
            return Err("DSH startup was canceled.".into());
        }
        // Disarm only the startup guard. The returned owner holds a separate
        // handle to the same cancellation token.
        guard.0.take();
        Ok(Self {
            client: Client(calls),
            requests,
            cancel,
            exit: Some(exit),
            limits,
        })
    }

    pub fn client(&self) -> Client {
        self.client.clone()
    }
    pub fn limits(&self) -> Limits {
        self.limits
    }
    pub async fn next_request(&mut self) -> Option<Request> {
        self.requests.recv().await
    }

    pub async fn shutdown(mut self) -> Result<Exit, String> {
        self.cancel.cancel();
        self.exit
            .take()
            .unwrap()
            .await
            .map_err(|_| "DSH cleanup receipt was lost.".into())
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct Writer {
    queue: SyncSender<Vec<u8>>,
    bytes: Arc<AtomicUsize>,
    thread: thread::JoinHandle<io::Result<()>>,
}

impl Writer {
    fn start(mut pipe: File) -> io::Result<Self> {
        let (queue, receiver) = sync_channel::<Vec<u8>>(QUEUED_FRAMES - 1);
        let bytes = Arc::new(AtomicUsize::new(0));
        let used = bytes.clone();
        let thread = thread::Builder::new()
            .name("dolores-dsh-writer".into())
            .spawn(move || {
                for frame in receiver {
                    let result = pipe.write_all(&frame);
                    used.fetch_sub(frame.len(), Ordering::Relaxed);
                    result?;
                }
                Ok(())
            })?;
        Ok(Self {
            queue,
            bytes,
            thread,
        })
    }

    fn send(&self, data: Vec<u8>) -> Result<(), String> {
        let len = data.len();
        if self.bytes.fetch_add(len, Ordering::Relaxed) + len > QUEUED_BYTES
            || self.queue.try_send(data).is_err()
        {
            self.bytes.fetch_sub(len, Ordering::Relaxed);
            return Err("DSH pipe backpressure exceeded the connection budget.".into());
        }
        Ok(())
    }

    fn finish(self) -> bool {
        drop(self.queue);
        let until = Instant::now() + Duration::from_millis(100);
        while !self.thread.is_finished() && Instant::now() < until {
            thread::sleep(Duration::from_millis(2));
        }
        self.thread.is_finished() && self.thread.join().is_ok()
    }
}

struct Inbound {
    cancel: CancellationToken,
    deadline: Instant,
    reply: oneshot::Receiver<Result<Value, ServiceError>>,
}

struct Peer {
    writer: Writer,
    inbound: mpsc::Sender<Request>,
    limits: Limits,
    next: u64,
    last_received: u64,
    calls: HashMap<u64, Call>,
    requests: HashMap<u64, Inbound>,
}

impl Peer {
    fn receive(&mut self, frame: Frame) -> Result<(), String> {
        match frame {
            Frame::Hello { .. } => Err("Duplicate DSH Hello.".into()),
            Frame::Call {
                id,
                method,
                payload,
            } => {
                if id <= self.last_received
                    || id > MAX_ID
                    || !valid_method(&method)
                    || self.requests.len() >= self.limits.pending_requests
                {
                    return Err("DSH request sequence or pending limit violated.".into());
                }
                let (reply, result) = oneshot::channel();
                let cancel = CancellationToken::new();
                self.inbound
                    .try_send(Request {
                        method,
                        payload,
                        cancel: cancel.clone(),
                        reply,
                    })
                    .map_err(|_| "DSH incoming request consumer is unavailable or stalled.")?;
                self.last_received = id;
                self.requests.insert(
                    id,
                    Inbound {
                        cancel,
                        deadline: Instant::now() + REQUEST,
                        reply: result,
                    },
                );
                Ok(())
            }
            Frame::Result { id, payload } => self.complete(id, Ok(payload)),
            Frame::Error { id, code } => self.complete(id, Err(code.message().into())),
            Frame::Cancel { id } => {
                if id == 0 || id > self.last_received {
                    return Err("Unmatched DSH cancellation.".into());
                }
                if let Some(request) = self.requests.get(&id) {
                    request.cancel.cancel();
                }
                Ok(())
            }
        }
    }

    fn complete(&mut self, id: u64, result: Result<Value, String>) -> Result<(), String> {
        if id == 0 || id > self.next {
            return Err("Unmatched DSH result.".into());
        }
        if let Some(call) = self.calls.remove(&id) {
            let outcome = if call.cancel.is_cancelled() {
                Err("DSH request canceled.".into())
            } else if Instant::now() >= call.deadline {
                Err("DSH request timed out.".into())
            } else {
                result
            };
            let _ = call.reply.send(outcome);
        }
        Ok(())
    }

    fn call(&mut self, mut call: Call) -> Result<(), String> {
        if call.reply.is_closed() || call.cancel.is_cancelled() || Instant::now() >= call.deadline {
            let _ = call.reply.send(Err(
                "DSH request canceled or expired before dispatch.".into()
            ));
            return Ok(());
        }
        if self.calls.len() >= self.limits.pending_requests || self.next == MAX_ID {
            let _ = call
                .reply
                .send(Err("DSH pending request limit reached.".into()));
            return Ok(());
        }
        let id = self.next + 1;
        let frame = Frame::Call {
            id,
            method: std::mem::take(&mut call.method),
            payload: std::mem::take(&mut call.payload),
        };
        match encode(&frame, self.limits.frame_bytes) {
            Ok(bytes) => {
                self.writer.send(bytes)?;
                self.next = id;
                self.calls.insert(id, call);
            }
            Err(error) => {
                let _ = call.reply.send(Err(error));
            }
        }
        Ok(())
    }

    fn service(&mut self) -> Result<(), String> {
        let now = Instant::now();
        let cutoff = self.limits.frame_bytes;
        let mut canceled = Vec::new();
        for (id, call) in &self.calls {
            if call.reply.is_closed() || call.cancel.is_cancelled() || now >= call.deadline {
                canceled.push(*id);
            }
        }
        for id in canceled {
            let call = self.calls.remove(&id).unwrap();
            let error = if call.cancel.is_cancelled() || call.reply.is_closed() {
                "DSH request canceled."
            } else {
                "DSH request timed out."
            };
            let _ = call.reply.send(Err(error.into()));
            self.writer.send(encode(&Frame::Cancel { id }, cutoff)?)?;
        }
        let mut finished = Vec::new();
        for (&id, request) in &mut self.requests {
            let outcome = match request.reply.try_recv() {
                Ok(value) => value,
                Err(oneshot::error::TryRecvError::Closed) => Err(ServiceError::HandlerFailed),
                Err(oneshot::error::TryRecvError::Empty) if now >= request.deadline => {
                    return Err("DSH incoming request consumer exceeded its deadline.".into());
                }
                Err(oneshot::error::TryRecvError::Empty) => continue,
            };
            finished.push(id);
            if request.cancel.is_cancelled() {
                continue;
            }
            let frame = match outcome {
                Ok(payload) => Frame::Result { id, payload },
                Err(code) => Frame::Error { id, code },
            };
            let bytes = encode(&frame, cutoff).or_else(|_| {
                encode(
                    &Frame::Error {
                        id,
                        code: ServiceError::ResponseTooLarge,
                    },
                    cutoff,
                )
            })?;
            self.writer.send(bytes)?;
        }
        for id in finished {
            self.requests.remove(&id);
        }
        Ok(())
    }

    fn finish(self, error: &str) -> Writer {
        for (_, call) in self.calls {
            let _ = call.reply.send(Err(error.into()));
        }
        for (_, request) in self.requests {
            request.cancel.cancel();
        }
        self.writer
    }
}

fn supervise(
    launch: Launch,
    mut queue: mpsc::Receiver<Call>,
    inbound: mpsc::Sender<Request>,
    ready: oneshot::Sender<Result<Limits, String>>,
    cancel: &CancellationToken,
) -> Exit {
    let mut ready = Some(ready);
    let startup = Instant::now() + STARTUP;
    let mut diagnostic_bytes = 0u64;
    let fail = |reason: String| Exit {
        cleanup_complete: true,
        error: Some(reason),
        diagnostic_bytes: 0,
    };
    let hello = Hello::new(
        format!(
            "sha256:{:x}",
            Sha256::digest(include_bytes!("../../../adapters/dsh/baseline.json"))
        ),
        launch.capabilities,
    );
    if let Err(error) = hello.negotiate(&hello, &[]) {
        return fail(error);
    }
    let args = [launch.entrypoint.to_string_lossy().into_owned()];
    let env: Vec<_> = ["SystemRoot", "WINDIR"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok().map(|value| (name.into(), value)))
        .collect();
    let (mut process, stdin, mut stdout, mut stderr) = match spawn_capped_stdio(
        &launch.runtime,
        &args,
        &launch.directory,
        &env,
        PIPE_PROCESS_LIMIT,
        cancel,
    ) {
        Ok(io) => io,
        Err(error) => return fail(error),
    };
    let writer = match Writer::start(stdin) {
        Ok(writer) => writer,
        Err(_) => {
            return Exit {
                cleanup_complete: process.stop_checked(),
                ..fail("DSH input writer is unavailable.".into())
            }
        }
    };
    let mut peer = Peer {
        writer,
        inbound,
        limits: Limits {
            frame_bytes: HELLO_BYTES,
            event_bytes: 0,
            pending_requests: 0,
        },
        next: 0,
        last_received: 0,
        calls: HashMap::new(),
        requests: HashMap::new(),
    };
    let result = (|| {
        // Keep immutable local Hello until the remote limits are validated.
        peer.writer.send(encode(
            &Frame::Hello {
                hello: hello.clone(),
            },
            HELLO_BYTES,
        )?)?;
        let mut decoder = Decoder::default();
        let mut chunk = [0u8; 8192];
        'supervising: while !cancel.is_cancelled() {
            if ready.is_some() && Instant::now() >= startup {
                return Err("DSH Hello timed out.".into());
            }
            match read_available(&mut stderr, &mut chunk) {
                Ok(size) => diagnostic_bytes = diagnostic_bytes.saturating_add(size as u64),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => (),
                Err(_) => return Err("DSH diagnostic pipe failed.".into()),
            }
            let mut read = false;
            match read_available(&mut stdout, &mut chunk) {
                Ok(0) => {
                    return Err(if decoder.pending() {
                        "DSH process closed with a partial frame."
                    } else {
                        "DSH process closed its output pipe."
                    }
                    .into())
                }
                Ok(size) => {
                    read = true;
                    decoder.append(&chunk[..size]);
                    while let Some(frame) = decoder.next(peer.limits.frame_bytes)? {
                        if cancel.is_cancelled() {
                            break 'supervising;
                        }
                        if let Some(waiter) = ready.take() {
                            let Frame::Hello { hello: remote } = frame else {
                                let error = "DSH Hello must precede calls.".to_owned();
                                let _ = waiter.send(Err(error.clone()));
                                return Err(error);
                            };
                            match hello.negotiate(&remote, &launch.required) {
                                Ok(limits) => {
                                    peer.limits = limits;
                                    let _ = waiter.send(Ok(limits));
                                }
                                Err(error) => {
                                    let _ = waiter.send(Err(error.clone()));
                                    return Err(error);
                                }
                            }
                        } else {
                            peer.receive(frame)?;
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => (),
                Err(_) => return Err("DSH output pipe failed.".into()),
            }
            if peer.writer.thread.is_finished() {
                return Err("DSH input pipe closed.".into());
            }
            if !read
                && process
                    .try_exit()
                    .map_err(|_| "Cannot inspect the owned DSH process.")?
                    .is_some()
            {
                return Err("The owned DSH process exited.".into());
            }
            if cancel.is_cancelled() {
                break;
            }
            if ready.is_none() {
                peer.service()?;
                for _ in 0..PENDING_REQUESTS {
                    if cancel.is_cancelled() {
                        break 'supervising;
                    }
                    let Ok(call) = queue.try_recv() else { break };
                    peer.call(call)?;
                }
            }
            if !read {
                thread::sleep(Duration::from_millis(2));
            }
        }
        Ok(())
    })();
    let error = result.err();
    let reason = error.as_deref().unwrap_or("The DSH process was stopped.");
    if let Some(ready) = ready {
        let _ = ready.send(Err(reason.into()));
    }
    let writer = peer.finish(reason);
    queue.close();
    while let Ok(call) = queue.try_recv() {
        let _ = call.reply.send(Err(reason.into()));
    }
    let process_clean = process.stop_checked();
    let writer_clean = writer.finish();
    Exit {
        cleanup_complete: process_clean && writer_clean,
        error,
        diagnostic_bytes,
    }
}

#[cfg(test)]
mod tests;
