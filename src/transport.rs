use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex as AsyncMutex, mpsc, oneshot};
use tokio::task::{AbortHandle, Id, JoinHandle, JoinSet};

use crate::approvals::{ApprovalRequest, AsyncApprovalHandler};
use crate::config::{ApprovalHandler, CodexConfig};
use crate::error::{Error, JsonRpcError, Result};
use crate::types::Notification;

type NotificationSender = mpsc::UnboundedSender<Result<Notification>>;
pub(crate) type NotificationReceiver = mpsc::UnboundedReceiver<Result<Notification>>;

#[derive(Debug)]
pub(crate) struct TurnSubscription {
    pub(crate) id: u64,
    pub(crate) receiver: NotificationReceiver,
}

#[derive(Debug, Default)]
struct TurnState {
    thread_id: Option<String>,
    events: Vec<Notification>,
    routes: HashMap<u64, NotificationSender>,
}

type NotificationCallback = dyn Fn(Option<&Notification>) + Send + Sync;
struct Observer(Mutex<Option<Box<NotificationCallback>>>);

impl Observer {
    fn notify(&self, frame: Option<&Notification>) {
        // A writer failure may race a final frame. Never send a frame after EOF.
        let mut callback = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(frame) = frame {
            if let Some(send) = callback.as_ref() {
                send(Some(frame));
            }
        } else if let Some(send) = callback.take() {
            // The reader can be unwinding from a panic in this same callback.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| send(None)));
        }
    }
}

impl std::fmt::Debug for Observer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Observer")
    }
}

#[derive(Debug)]
struct Router {
    observer: OnceLock<Option<Observer>>,
    responses: Mutex<HashMap<String, oneshot::Sender<Result<Value>>>>,
    turn_states: Mutex<HashMap<String, TurnState>>,
    turn_started: tokio::sync::Notify,
    /// Turn requests in flight per thread. Locked after `turn_states`.
    turn_requests: Mutex<HashMap<String, usize>>,
    next_turn_subscription: AtomicU64,
    login_routes: Mutex<HashMap<String, NotificationSender>>,
    pending_logins: Mutex<HashMap<String, VecDeque<Notification>>>,
    global_tx: NotificationSender,
    /// Set before the routes are drained, so a waiter is either drained or sees it.
    failure: OnceLock<String>,
}

impl Router {
    fn new(global_tx: NotificationSender) -> Self {
        Self {
            observer: OnceLock::new(),
            responses: Mutex::new(HashMap::new()),
            turn_states: Mutex::new(HashMap::new()),
            turn_started: tokio::sync::Notify::new(),
            turn_requests: Mutex::new(HashMap::new()),
            next_turn_subscription: AtomicU64::new(1),
            login_routes: Mutex::new(HashMap::new()),
            pending_logins: Mutex::new(HashMap::new()),
            global_tx,
            failure: OnceLock::new(),
        }
    }

    fn failure(&self) -> Option<Error> {
        self.failure
            .get()
            .map(|reason| Error::TransportClosed(reason.clone()))
    }

    fn register_response(&self, id: String, sender: oneshot::Sender<Result<Value>>) {
        let mut responses = self
            .responses
            .lock()
            .expect("response router lock poisoned");
        if let Some(failure) = self.failure() {
            let _ = sender.send(Err(failure));
        } else {
            responses.insert(id, sender);
        }
    }

    fn discard_response(&self, id: &str) {
        self.responses
            .lock()
            .expect("response router lock poisoned")
            .remove(id);
    }

    fn route_response(&self, message: &Map<String, Value>) {
        let Some(id) = message.get("id").map(request_id_key) else {
            return;
        };
        let Some(sender) = self
            .responses
            .lock()
            .expect("response router lock poisoned")
            .remove(&id)
        else {
            return;
        };

        let result = if let Some(Value::Object(error)) = message.get("error") {
            let code = error.get("code").and_then(Value::as_i64).unwrap_or(-32000);
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_owned();
            let data = error.get("data").cloned();
            Err(Error::JsonRpc(JsonRpcError::new(code, message, data)))
        } else if message.contains_key("error") {
            Err(Error::InvalidResponse {
                method: "JSON-RPC",
                message: "malformed error response".into(),
            })
        } else {
            Ok(message.get("result").cloned().unwrap_or(Value::Null))
        };
        let _ = sender.send(result);
    }

    fn begin_turn_request(&self, thread_id: &str) -> HashMap<String, usize> {
        let states = self.turn_states.lock().expect("turn router lock poisoned");
        *self
            .turn_requests
            .lock()
            .expect("turn request lock poisoned")
            .entry(thread_id.to_owned())
            .or_default() += 1;
        states
            .iter()
            .map(|(turn_id, state)| (turn_id.clone(), state.events.len()))
            .collect()
    }

    fn end_turn_request(&self, thread_id: &str) {
        let mut states = self.turn_states.lock().expect("turn router lock poisoned");
        let mut requests = self
            .turn_requests
            .lock()
            .expect("turn request lock poisoned");
        if let Some(count) = requests.get_mut(thread_id) {
            *count -= 1;
            if *count == 0 {
                requests.remove(thread_id);
            }
        }
        drop(requests);
        states.retain(|_, state| self.keep_turn(state));
    }

    /// Drops events no turn request can still ask for, and tells whether the turn is in use.
    fn keep_turn(&self, state: &mut TurnState) -> bool {
        let requests = self
            .turn_requests
            .lock()
            .expect("turn request lock poisoned");
        let requested = state
            .thread_id
            .as_ref()
            .map_or(!requests.is_empty(), |id| requests.contains_key(id));
        if !requested {
            state.events.clear();
        }
        requested || !state.routes.is_empty()
    }

    fn subscribe_turn(&self, turn_id: &str, cursor: usize) -> TurnSubscription {
        let (sender, receiver) = mpsc::unbounded_channel();
        let id = self.next_turn_subscription.fetch_add(1, Ordering::Relaxed);
        let mut states = self.turn_states.lock().expect("turn router lock poisoned");
        let state = states.entry(turn_id.to_owned()).or_default();
        for notification in state.events.iter().skip(cursor) {
            let _ = sender.send(Ok(notification.clone()));
        }
        if let Some(failure) = self.failure() {
            let _ = sender.send(Err(failure));
        } else {
            state.routes.insert(id, sender);
        }
        TurnSubscription { id, receiver }
    }

    fn unsubscribe_turn(&self, turn_id: &str, subscription_id: u64) {
        let mut states = self.turn_states.lock().expect("turn router lock poisoned");
        let remove = states.get_mut(turn_id).is_some_and(|state| {
            state.routes.remove(&subscription_id);
            !self.keep_turn(state)
        });
        if remove {
            states.remove(turn_id);
        }
    }

    fn subscribe_login(&self, login_id: &str) -> Result<NotificationReceiver> {
        let (sender, receiver) = mpsc::unbounded_channel();
        let mut routes = self
            .login_routes
            .lock()
            .expect("login router lock poisoned");
        if routes.contains_key(login_id) {
            return Err(Error::StreamConsumed);
        }
        if let Some(failure) = self.failure() {
            return Err(failure);
        }
        routes.insert(login_id.to_owned(), sender.clone());

        if let Some(pending) = self
            .pending_logins
            .lock()
            .expect("pending login router lock poisoned")
            .remove(login_id)
        {
            for notification in pending {
                let _ = sender.send(Ok(notification));
            }
        }
        Ok(receiver)
    }

    fn unsubscribe_login(&self, login_id: &str) {
        self.login_routes
            .lock()
            .expect("login router lock poisoned")
            .remove(login_id);
        self.pending_logins
            .lock()
            .expect("pending login router lock poisoned")
            .remove(login_id);
    }

    fn route_notification(&self, notification: Notification) {
        let observer = self.observer.get().and_then(Option::as_ref);
        if let Some(observer) = observer {
            observer.notify(Some(&notification));
        }
        if let Some(login_id) = notification.login_id().map(str::to_owned) {
            let routes = self
                .login_routes
                .lock()
                .expect("login router lock poisoned");
            if let Some(sender) = routes.get(&login_id) {
                let _ = sender.send(Ok(notification));
            } else {
                self.pending_logins
                    .lock()
                    .expect("pending login router lock poisoned")
                    .entry(login_id)
                    .or_default()
                    .push_back(notification);
            }
            return;
        }

        if let Some(turn_id) = notification.turn_id().map(str::to_owned) {
            let thread_id = notification.thread_id().map(str::to_owned);
            let mut states = self.turn_states.lock().expect("turn router lock poisoned");
            let state = states.entry(turn_id.clone()).or_default();
            state.thread_id = thread_id.or_else(|| state.thread_id.clone());
            state.events.push(notification.clone());
            state
                .routes
                .retain(|_, sender| sender.send(Ok(notification.clone())).is_ok());
            if !self.keep_turn(state) {
                states.remove(&turn_id);
            } else if notification.method == "turn/started" {
                self.turn_started.notify_waiters();
            }
            return;
        }

        if observer.is_none() {
            let _ = self.global_tx.send(Ok(notification));
        }
    }

    fn fail_all(&self, reason: &str) {
        if self.failure.set(reason.into()).is_err() {
            return;
        }
        self.turn_started.notify_waiters();
        if let Some(Some(observer)) = self.observer.get() {
            observer.notify(None);
        }
        let responses = std::mem::take(
            &mut *self
                .responses
                .lock()
                .expect("response router lock poisoned"),
        );
        for (_, sender) in responses {
            let _ = sender.send(Err(Error::TransportClosed(reason.into())));
        }

        self.turn_states
            .lock()
            .expect("turn router lock poisoned")
            .retain(|_, state| {
                for (_, sender) in state.routes.drain() {
                    let _ = sender.send(Err(Error::TransportClosed(reason.into())));
                }
                self.keep_turn(state)
            });

        let login_routes = std::mem::take(
            &mut *self
                .login_routes
                .lock()
                .expect("login router lock poisoned"),
        );
        for (_, sender) in login_routes {
            let _ = sender.send(Err(Error::TransportClosed(reason.into())));
        }

        self.pending_logins
            .lock()
            .expect("pending login router lock poisoned")
            .clear();
        let _ = self
            .global_tx
            .send(Err(Error::TransportClosed(reason.into())));
    }
}

struct FailOnDrop(Arc<Router>);

impl Drop for FailOnDrop {
    fn drop(&mut self) {
        self.0.fail_all("Codex reader stopped");
    }
}

/// Keeps a thread's turn events from before a turn request until its caller has subscribed.
#[derive(Debug)]
pub(crate) struct TurnRequest {
    router: Arc<Router>,
    thread_id: String,
    cursors: HashMap<String, usize>,
}

impl TurnRequest {
    /// Compaction acknowledges the request without returning the turn ID.
    /// Search buffered events first, including starts preceding the reply.
    pub(crate) async fn started_turn(&self) -> Result<String> {
        loop {
            let notified = self.router.turn_started.notified();
            let found = self
                .router
                .turn_states
                .lock()
                .expect("turn router lock poisoned")
                .iter()
                .find_map(|(id, state)| {
                    let cursor = self.cursors.get(id).copied().unwrap_or_default();
                    state
                        .events
                        .iter()
                        .skip(cursor)
                        .any(|event| {
                            event.method == "turn/started"
                                && event.thread_id() == Some(&self.thread_id)
                        })
                        .then(|| id.clone())
                });
            if let Some(id) = found {
                return Ok(id);
            }
            if let Some(error) = self.router.failure() {
                return Err(error);
            }
            notified.await;
        }
    }

    pub(crate) fn subscribe(self, turn_id: &str) -> TurnSubscription {
        let cursor = self.cursors.get(turn_id).copied().unwrap_or(0);
        self.router.subscribe_turn(turn_id, cursor)
    }
}

impl Drop for TurnRequest {
    fn drop(&mut self) {
        self.router.end_turn_request(&self.thread_id);
    }
}

struct Outgoing {
    line: Vec<u8>,
    written: oneshot::Sender<Result<()>>,
}

fn request_id_key(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

struct Inner {
    child: AsyncMutex<Option<Child>>,
    writer: mpsc::UnboundedSender<Outgoing>,
    router: Arc<Router>,
    global_rx: AsyncMutex<NotificationReceiver>,
    writer_task: AsyncMutex<Option<JoinHandle<()>>>,
    reader_task: AsyncMutex<Option<JoinHandle<()>>>,
    stderr_task: AsyncMutex<Option<JoinHandle<()>>>,
    request_id: AtomicU64,
    closed: AtomicBool,
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransportInner")
            .field("request_id", &self.request_id)
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

/// Concurrent JSON-RPC stdio transport.
#[derive(Clone, Debug)]
pub(crate) struct Transport {
    inner: Arc<Inner>,
}

impl Transport {
    pub(crate) fn observe(&self, observer: Box<NotificationCallback>) -> Result<()> {
        self.inner
            .router
            .observer
            .set(Some(Observer(Mutex::new(Some(observer)))))
            .map_err(|_| {
                Error::InvalidConfiguration("Notification consumer already selected".into())
            })?;
        if let Some(error) = self.inner.router.failure() {
            return Err(error);
        }
        Ok(())
    }

    pub(crate) async fn pid(&self) -> Option<u32> {
        self.inner.child.lock().await.as_ref()?.id()
    }

    pub(crate) fn start(config: &CodexConfig) -> Result<Self> {
        let mut command = build_command(config)?;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = &config.cwd {
            command.current_dir(cwd);
        }
        command.envs(&config.env);

        let mut child = command.spawn().map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Error::BinaryNotFound(error.to_string())
            } else {
                Error::Launch(error)
            }
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::TransportClosed("stdin unavailable".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::TransportClosed("stdout unavailable".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| Error::TransportClosed("stderr unavailable".into()))?;

        let (global_tx, global_rx) = mpsc::unbounded_channel();
        let router = Arc::new(Router::new(global_tx));
        let (writer, outgoing) = mpsc::unbounded_channel();
        let stderr_lines = Arc::new(Mutex::new(VecDeque::with_capacity(400)));

        let writer_task = tokio::spawn(writer_loop(stdin, outgoing, Arc::clone(&router)));
        let reader_task = tokio::spawn(reader_loop(
            stdout,
            Arc::clone(&router),
            writer.downgrade(),
            Arc::clone(&config.approval_handler),
            config.async_approval_handler.clone(),
            Arc::clone(&stderr_lines),
        ));
        let stderr_task = tokio::spawn(stderr_loop(stderr, stderr_lines));

        Ok(Self {
            inner: Arc::new(Inner {
                child: AsyncMutex::new(Some(child)),
                writer,
                router,
                global_rx: AsyncMutex::new(global_rx),
                writer_task: AsyncMutex::new(Some(writer_task)),
                reader_task: AsyncMutex::new(Some(reader_task)),
                stderr_task: AsyncMutex::new(Some(stderr_task)),
                request_id: AtomicU64::new(1),
                closed: AtomicBool::new(false),
            }),
        })
    }

    pub(crate) async fn request<T: DeserializeOwned>(
        &self,
        method: &'static str,
        params: Option<Value>,
    ) -> Result<T> {
        let result = self.request_value(method, params).await?;
        serde_json::from_value(result).map_err(|error| Error::InvalidResponse {
            method,
            message: error.to_string(),
        })
    }

    pub(crate) async fn request_value(
        &self,
        method: &'static str,
        params: Option<Value>,
    ) -> Result<Value> {
        if self.inner.closed.load(Ordering::Acquire) {
            return Err(Error::TransportClosed("client is closed".into()));
        }
        let id = self
            .inner
            .request_id
            .fetch_add(1, Ordering::Relaxed)
            .to_string();
        let (sender, mut receiver) = oneshot::channel();
        self.inner.router.register_response(id.clone(), sender);

        let mut message = Map::new();
        message.insert("id".into(), Value::String(id.clone()));
        message.insert("method".into(), Value::String(method.into()));
        if let Some(params) = params {
            message.insert("params".into(), params);
        }

        let message = Value::Object(message);
        let response = tokio::select! {
            biased;
            response = &mut receiver => response,
            written = write_message(&self.inner.writer, &message) => {
                if let Err(error) = written {
                    self.inner.router.discard_response(&id);
                    return Err(error);
                }
                receiver.await
            }
        };
        response.map_err(|_| Error::TransportClosed("response router stopped".into()))?
    }

    pub(crate) async fn notify(&self, method: &str, params: Option<Value>) -> Result<()> {
        let mut message = Map::new();
        message.insert("method".into(), Value::String(method.into()));
        if let Some(params) = params {
            message.insert("params".into(), params);
        }
        write_message(&self.inner.writer, &Value::Object(message)).await
    }

    pub(crate) fn begin_turn_request(&self, thread_id: &str) -> TurnRequest {
        TurnRequest {
            router: Arc::clone(&self.inner.router),
            thread_id: thread_id.to_owned(),
            cursors: self.inner.router.begin_turn_request(thread_id),
        }
    }

    pub(crate) fn unsubscribe_turn(&self, turn_id: &str, subscription_id: u64) {
        self.inner.router.unsubscribe_turn(turn_id, subscription_id);
    }

    pub(crate) fn subscribe_login(&self, login_id: &str) -> Result<NotificationReceiver> {
        self.inner.router.subscribe_login(login_id)
    }

    pub(crate) fn unsubscribe_login(&self, login_id: &str) {
        self.inner.router.unsubscribe_login(login_id);
    }

    pub(crate) async fn next_global_notification(&self) -> Result<Notification> {
        if self.inner.router.observer.get_or_init(|| None).is_some() {
            return Err(Error::InvalidConfiguration(
                "An observer owns notifications".into(),
            ));
        }
        let mut notifications = self.inner.global_rx.lock().await;
        if notifications.is_empty() {
            if let Some(failure) = self.inner.router.failure() {
                return Err(failure);
            }
        }
        notifications
            .recv()
            .await
            .unwrap_or_else(|| Err(Error::TransportClosed("notification router stopped".into())))
    }

    pub(crate) async fn close(&self) -> Result<()> {
        if self.inner.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }

        if let Some(task) = self.inner.writer_task.lock().await.take() {
            task.abort();
            let _ = task.await;
        }
        if let Some(mut child) = self.inner.child.lock().await.take() {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        }

        if let Some(task) = self.inner.reader_task.lock().await.take() {
            task.abort();
            let _ = tokio::time::timeout(Duration::from_millis(500), task).await;
        }
        if let Some(task) = self.inner.stderr_task.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_millis(500), task).await;
        }
        self.inner.router.fail_all("client closed");
        Ok(())
    }
}

fn build_command(config: &CodexConfig) -> Result<Command> {
    if let Some(arguments) = &config.launch_args_override {
        let Some((program, arguments)) = arguments.split_first() else {
            return Err(Error::InvalidConfiguration(
                "launch_args_override cannot be empty".into(),
            ));
        };
        if program.is_empty() {
            return Err(Error::InvalidConfiguration(
                "launch_args_override program cannot be empty".into(),
            ));
        }
        let mut command = Command::new(program);
        command.args(arguments);
        return Ok(command);
    }

    let program = config
        .codex_bin
        .as_ref()
        .map(|path| path.as_os_str().to_owned())
        .or_else(|| config.env.get(OsStr::new("CODEX_BINARY")).cloned())
        .or_else(|| std::env::var_os("CODEX_BINARY"))
        .unwrap_or_else(|| OsString::from("codex"));
    if config.codex_bin.is_some() && !std::path::Path::new(&program).is_file() {
        return Err(Error::BinaryNotFound(
            std::path::Path::new(&program).display().to_string(),
        ));
    }

    let mut command = Command::new(program);
    for value in &config.config_overrides {
        command.arg("--config").arg(value);
    }
    command.args(["app-server", "--listen", "stdio://"]);
    Ok(command)
}

fn queue_message(
    writer: &mpsc::UnboundedSender<Outgoing>,
    message: &Value,
) -> Result<oneshot::Receiver<Result<()>>> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    let (written, receiver) = oneshot::channel();
    writer
        .send(Outgoing { line, written })
        .map_err(|_| Error::TransportClosed("Codex process is not running".into()))?;
    Ok(receiver)
}

async fn write_message(writer: &mpsc::UnboundedSender<Outgoing>, message: &Value) -> Result<()> {
    queue_message(writer, message)?
        .await
        .map_err(|_| Error::TransportClosed("Codex process is not running".into()))?
}

/// Owns stdin, so that a write neither blocks the reader nor stops halfway with its caller.
async fn writer_loop(
    mut stdin: ChildStdin,
    mut outgoing: mpsc::UnboundedReceiver<Outgoing>,
    router: Arc<Router>,
) {
    while let Some(Outgoing { line, written }) = outgoing.recv().await {
        let result = async {
            stdin.write_all(&line).await?;
            stdin.flush().await
        }
        .await;
        if let Err(Err(error)) = written.send(result.map_err(Error::Io)) {
            router.fail_all(&error.to_string());
        }
    }
}

#[derive(Default)]
struct PendingApprovals {
    tasks: JoinSet<Result<Value>>,
    requests: HashMap<Id, (Value, AbortHandle)>,
}

impl PendingApprovals {
    fn start(
        &mut self,
        handler: AsyncApprovalHandler,
        id: Value,
        method: String,
        params: Value,
        ordered: bool,
    ) {
        // Observers reserve the route in wire order. The decision always runs off the reader.
        let request = ApprovalRequest::decode(&method, params)
            .map_err(|error| JsonRpcError::new(-32602, error.to_string(), None));
        let task = if ordered {
            let response = request.and_then(|r| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handler(r)))
                    .map_err(|_| JsonRpcError::new(-32603, "approval handler stopped".into(), None))
            });
            self.tasks
                .spawn(async move { response?.await?.encode(&method) })
        } else {
            self.tasks
                .spawn(async move { handler(request?).await?.encode(&method) })
        };
        self.requests.insert(task.id(), (id, task));
    }

    fn resolve(&mut self, request_id: &Value) {
        self.requests.retain(|_, (id, task)| {
            if id == request_id {
                task.abort();
                return false;
            }
            true
        });
    }

    async fn next_reply(&mut self) -> Option<Value> {
        while let Some(result) = self.tasks.join_next_with_id().await {
            let (task_id, result) = match result {
                Ok(reply) => reply,
                Err(error) => (
                    error.id(),
                    Err(Error::InvalidConfiguration(
                        "approval handler stopped".into(),
                    )),
                ),
            };
            // Codex can resolve a prompt just as its task finishes, before we see the result.
            if let Some((id, _)) = self.requests.remove(&task_id) {
                return Some(match result {
                    Err(Error::JsonRpc(error)) => json!({"id": id, "error": {
                        "code": error.code, "message": error.message, "data": error.data
                    }}),
                    result => approval_reply(&id, result),
                });
            }
        }
        None
    }
}

fn approval_reply(id: &Value, result: Result<Value>) -> Value {
    match result {
        Ok(value) => json!({"id": id, "result": value}),
        Err(error) => json!({
            "id": id,
            "error": {"code": -32603, "message": error.to_string()}
        }),
    }
}

fn queue_reply(writer: &mpsc::WeakUnboundedSender<Outgoing>, reply: &Value) -> Result<()> {
    let writer = writer
        .upgrade()
        .ok_or_else(|| Error::TransportClosed("writer closed".into()))?;
    queue_message(&writer, reply).map(drop)
}

async fn reader_loop(
    stdout: tokio::process::ChildStdout,
    router: Arc<Router>,
    writer: mpsc::WeakUnboundedSender<Outgoing>,
    approval_handler: ApprovalHandler,
    async_handler: Option<AsyncApprovalHandler>,
    stderr_lines: Arc<Mutex<VecDeque<String>>>,
) {
    let _fail_waiters = FailOnDrop(Arc::clone(&router));
    let mut lines = BufReader::new(stdout).lines();
    let mut pending = PendingApprovals::default();
    loop {
        let next = tokio::select! {
            Some(reply) = pending.next_reply(), if !pending.tasks.is_empty() => {
                if let Err(error) = queue_reply(&writer, &reply) {
                    router.fail_all(&error.to_string());
                    return;
                }
                continue;
            }
            line = lines.next_line() => line,
        };
        let line = match next {
            Ok(Some(line)) => line,
            Ok(None) => {
                let tail = stderr_lines
                    .lock()
                    .expect("stderr lock poisoned")
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                router.fail_all(&format!("Codex process closed stdout. stderr_tail={tail}"));
                return;
            }
            Err(error) => {
                router.fail_all(&format!("reading Codex stdout failed: {error}"));
                return;
            }
        };

        let Value::Object(message) = (match serde_json::from_str::<Value>(&line) {
            Ok(value) => value,
            Err(error) => {
                router.fail_all(&format!("invalid JSON-RPC line: {error}"));
                return;
            }
        }) else {
            router.fail_all("invalid JSON-RPC payload: expected object");
            return;
        };

        let method = message.get("method").and_then(Value::as_str);
        match (method, message.get("id")) {
            (Some(method), Some(id)) => {
                if let Some(handler) = &async_handler {
                    pending.start(
                        Arc::clone(handler),
                        id.clone(),
                        method.to_owned(),
                        message.get("params").cloned().unwrap_or(Value::Null),
                        matches!(router.observer.get(), Some(Some(_))),
                    );
                    continue;
                }
                let response = approval_reply(id, approval_handler(method, message.get("params")));
                if let Err(error) = queue_reply(&writer, &response) {
                    router.fail_all(&error.to_string());
                    return;
                }
            }
            (Some(method), None) => {
                if method == "serverRequest/resolved" {
                    if let Some(id) = message
                        .get("params")
                        .and_then(|params| params.get("requestId"))
                    {
                        pending.resolve(id);
                    }
                }
                let notification = Notification::from_wire(
                    method.to_owned(),
                    message.get("params").cloned().unwrap_or(Value::Null),
                );
                router.route_notification(notification);
            }
            (None, _) => router.route_response(&message),
        }
    }
}

async fn stderr_loop(
    stderr: tokio::process::ChildStderr,
    stderr_lines: Arc<Mutex<VecDeque<String>>>,
) {
    let mut segments = BufReader::new(stderr).split(b'\n');
    while let Ok(Some(segment)) = segments.next_segment().await {
        let line = String::from_utf8_lossy(&segment)
            .trim_end_matches('\r')
            .to_owned();
        let mut lines = stderr_lines.lock().expect("stderr lock poisoned");
        if lines.len() == 400 {
            lines.pop_front();
        }
        lines.push_back(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_config() -> (tempfile::TempDir, CodexConfig) {
        let temp = tempfile::tempdir().unwrap();
        let capture = temp.path().join("capture.jsonl");
        std::fs::write(&capture, "").unwrap();
        let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/mock_app_server.py");
        let mut config = CodexConfig {
            launch_args_override: Some(vec![
                "uv".into(),
                "run".into(),
                "--no-project".into(),
                "python".into(),
                script.into_os_string(),
            ]),
            cwd: Some(temp.path().into()),
            ..CodexConfig::default()
        };
        config
            .env
            .insert("MOCK_CODEX_CAPTURE".into(), capture.into_os_string());
        (temp, config)
    }

    #[test]
    fn rejects_empty_launch_override_and_missing_explicit_binary() {
        let config = CodexConfig {
            launch_args_override: Some(vec![]),
            ..CodexConfig::default()
        };
        assert!(matches!(
            build_command(&config),
            Err(Error::InvalidConfiguration(_))
        ));

        let config = CodexConfig {
            codex_bin: Some("/definitely/missing/codex".into()),
            ..CodexConfig::default()
        };
        assert!(matches!(
            build_command(&config),
            Err(Error::BinaryNotFound(_))
        ));

        let config = CodexConfig {
            launch_args_override: Some(vec![OsString::new()]),
            ..CodexConfig::default()
        };
        assert!(matches!(
            build_command(&config),
            Err(Error::InvalidConfiguration(_))
        ));
    }

    #[test]
    fn command_builder_preserves_overrides_and_codex_arguments() {
        let config = CodexConfig {
            launch_args_override: Some(vec!["mock".into(), "--flag".into()]),
            ..CodexConfig::default()
        };
        let command = build_command(&config).unwrap();
        assert_eq!(command.as_std().get_program(), "mock");
        assert_eq!(command.as_std().get_args().collect::<Vec<_>>(), ["--flag"]);

        let binary = tempfile::NamedTempFile::new().unwrap();
        let config = CodexConfig {
            codex_bin: Some(binary.path().into()),
            config_overrides: vec!["model=\"mock\"".into()],
            ..CodexConfig::default()
        };
        let command = build_command(&config).unwrap();
        assert_eq!(command.as_std().get_program(), binary.path());
        assert_eq!(
            command.as_std().get_args().collect::<Vec<_>>(),
            [
                "--config",
                "model=\"mock\"",
                "app-server",
                "--listen",
                "stdio://"
            ]
        );
    }

    #[test]
    fn request_ids_preserve_string_and_numeric_forms() {
        assert_eq!(request_id_key(&json!("abc")), "abc");
        assert_eq!(request_id_key(&json!(12)), "12");
    }

    fn router() -> (Router, NotificationReceiver) {
        let (global_tx, global_rx) = mpsc::unbounded_channel();
        (Router::new(global_tx), global_rx)
    }

    #[tokio::test]
    async fn compaction_waits_for_a_new_start_or_transport_failure() {
        let (router, _global) = router();
        let router = Arc::new(router);
        let begin = || TurnRequest {
            router: router.clone(),
            thread_id: "one".into(),
            cursors: router.begin_turn_request("one"),
        };
        let request = begin();
        let route = async {
            tokio::task::yield_now().await;
            router.route_notification(Notification::from_wire(
                "turn/started".into(),
                json!({"threadId":"one","turn":{"id":"a","items":[],"status":"inProgress"}}),
            ));
        };
        let (start, ()) = tokio::join!(request.started_turn(), route);
        assert_eq!(start.unwrap(), "a");
        let later = begin();
        let fail = async {
            tokio::task::yield_now().await;
            router.fail_all("disconnected");
        };
        let (start, ()) = tokio::join!(later.started_turn(), fail);
        assert!(matches!(start, Err(Error::TransportClosed(_))));
    }

    #[tokio::test]
    async fn response_router_maps_results_errors_and_malformed_errors() {
        let (router, _global) = router();

        let (sender, receiver) = oneshot::channel();
        router.register_response("one".into(), sender);
        router.route_response(
            json!({"id":"one","result":{"ok":true}})
                .as_object()
                .unwrap(),
        );
        assert_eq!(receiver.await.unwrap().unwrap(), json!({"ok":true}));

        let (sender, receiver) = oneshot::channel();
        router.register_response("two".into(), sender);
        router.route_response(
            json!({"id":"two","error":{"code":-32601,"message":"missing","data":{"x":1}}})
                .as_object()
                .unwrap(),
        );
        assert!(matches!(
            receiver.await.unwrap(),
            Err(Error::JsonRpc(error))
                if error.kind == crate::JsonRpcErrorKind::MethodNotFound
                    && error.data == Some(json!({"x":1}))
        ));

        let (sender, receiver) = oneshot::channel();
        router.register_response("three".into(), sender);
        router.route_response(json!({"id":"three","error":"bad"}).as_object().unwrap());
        assert!(matches!(
            receiver.await.unwrap(),
            Err(Error::InvalidResponse {
                method: "JSON-RPC",
                ..
            })
        ));

        let (sender, receiver) = oneshot::channel();
        router.register_response("four".into(), sender);
        router.route_response(json!({"id":"four"}).as_object().unwrap());
        assert_eq!(receiver.await.unwrap().unwrap(), Value::Null);
        router.route_response(json!({"result":true}).as_object().unwrap());
        router.route_response(json!({"id":"unknown","result":true}).as_object().unwrap());
        router.discard_response("unknown");
    }

    #[test]
    fn writer_failure_finishes_the_observer_before_late_frames() {
        let (router, _) = router();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let callback = move |n: Option<&Notification>| tx.send(n.is_some()).unwrap();
        let observer = Observer(Mutex::new(Some(Box::new(callback))));
        router.observer.set(Some(observer)).unwrap();
        router.route_notification(Notification::from_wire("first".into(), Value::Null));
        router.fail_all("writer failed");
        router.route_notification(Notification::from_wire("late".into(), Value::Null));
        router.fail_all("reader stopped");
        assert!(rx.try_recv().unwrap());
        assert!(!rx.try_recv().unwrap());
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn notification_router_buffers_and_fans_out_to_independent_subscribers() {
        let (router, mut global) = router();
        router.begin_turn_request("thread-1");
        let turn = Notification::from_wire(
            "future".into(),
            json!({"threadId":"thread-1","turnId":"turn-1"}),
        );
        router.route_notification(turn.clone());
        assert_eq!(router.begin_turn_request("thread-1")["turn-1"], 1);
        let first = router.subscribe_turn("turn-1", 0);
        let first_id = first.id;
        let mut first_events = first.receiver;
        assert_eq!(first_events.recv().await.unwrap().unwrap(), turn);
        let second = router.subscribe_turn("turn-1", 1);
        let second_id = second.id;
        let mut second_events = second.receiver;
        router.route_notification(turn.clone());
        assert_eq!(first_events.recv().await.unwrap().unwrap(), turn);
        assert_eq!(second_events.recv().await.unwrap().unwrap(), turn);

        let login = Notification::from_wire(
            "account/login/completed".into(),
            json!({"error":null,"loginId":"login-1","success":true}),
        );
        router.route_notification(login.clone());
        let mut login_events = router.subscribe_login("login-1").unwrap();
        assert_eq!(login_events.recv().await.unwrap().unwrap(), login);
        assert!(matches!(
            router.subscribe_login("login-1"),
            Err(Error::StreamConsumed)
        ));
        router.route_notification(login.clone());
        assert_eq!(login_events.recv().await.unwrap().unwrap(), login);

        let warning = Notification::from_wire("warning".into(), json!({"message":"warning"}));
        router.route_notification(warning.clone());
        assert_eq!(global.recv().await.unwrap().unwrap(), warning);

        router.unsubscribe_turn("turn-1", first_id);
        router.route_notification(turn.clone());
        assert_eq!(second_events.recv().await.unwrap().unwrap(), turn);
        router.unsubscribe_turn("turn-1", second_id);
        router.unsubscribe_login("login-1");
        router.route_notification(Notification::from_wire(
            "turn/completed".into(),
            json!({
                "threadId":"thread-1",
                "turn":{"id":"turn-1","items":[],"status":"completed"}
            }),
        ));
        router.route_notification(login);
        assert!(router.turn_states.lock().unwrap().contains_key("turn-1"));
        assert!(
            router
                .pending_logins
                .lock()
                .unwrap()
                .contains_key("login-1")
        );
        router.unsubscribe_login("login-1");
        assert!(router.pending_logins.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn router_failure_releases_every_waiter_and_clears_pending_events() {
        let (router, mut global) = router();
        let (response_sender, response) = oneshot::channel();
        router.register_response("one".into(), response_sender);
        let mut turn = router.subscribe_turn("turn-1", 0).receiver;
        let mut login = router.subscribe_login("login-1").unwrap();
        router.route_notification(Notification::from_wire(
            "future".into(),
            json!({"turnId":"pending-turn"}),
        ));
        router.route_notification(Notification::from_wire(
            "account/login/completed".into(),
            json!({"error":null,"loginId":"pending-login","success":true}),
        ));

        router.fail_all("stopped");
        assert!(matches!(
            response.await.unwrap(),
            Err(Error::TransportClosed(message)) if message == "stopped"
        ));
        assert!(matches!(
            turn.recv().await.unwrap(),
            Err(Error::TransportClosed(message)) if message == "stopped"
        ));
        assert!(matches!(
            login.recv().await.unwrap(),
            Err(Error::TransportClosed(message)) if message == "stopped"
        ));
        assert!(matches!(
            global.recv().await.unwrap(),
            Err(Error::TransportClosed(message)) if message == "stopped"
        ));
        assert!(router.turn_states.lock().unwrap().is_empty());
        assert!(router.pending_logins.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn transport_direct_operations_cover_typed_failures_and_idempotent_close() {
        let (_temp, mut config) = mock_config();
        config
            .env
            .insert("MOCK_CODEX_STARTUP_MODE".into(), "stderr".into());
        let transport = Transport::start(&config).unwrap();
        assert!(format!("{transport:?}").contains("TransportInner"));
        let _: Value = transport
            .request("initialize", Some(json!({"test":true})))
            .await
            .unwrap();
        transport
            .notify("initialized", Some(json!({"test":true})))
            .await
            .unwrap();
        assert!(matches!(
            transport.request::<u64>("model/list", None).await,
            Err(Error::InvalidResponse {
                method: "model/list",
                ..
            })
        ));

        transport.close().await.unwrap();
        transport.close().await.unwrap();
        assert!(matches!(
            transport.request_value("closed", None).await,
            Err(Error::TransportClosed(_))
        ));
        assert!(matches!(
            transport.notify("closed", None).await,
            Err(Error::TransportClosed(_))
        ));
    }

    #[tokio::test]
    async fn transport_classifies_spawn_and_invalid_wire_failures() {
        let config = CodexConfig {
            launch_args_override: Some(vec!["definitely-missing-codex-test-binary".into()]),
            ..CodexConfig::default()
        };
        assert!(matches!(
            Transport::start(&config),
            Err(Error::BinaryNotFound(_))
        ));

        let not_executable = tempfile::NamedTempFile::new().unwrap();
        let config = CodexConfig {
            launch_args_override: Some(vec![not_executable.path().into()]),
            ..CodexConfig::default()
        };
        assert!(matches!(Transport::start(&config), Err(Error::Launch(_))));

        for mode in ["invalid-json", "scalar-json"] {
            let (_temp, mut config) = mock_config();
            config
                .env
                .insert("MOCK_CODEX_STARTUP_MODE".into(), mode.into());
            let transport = Transport::start(&config).unwrap();
            assert!(matches!(
                transport.next_global_notification().await,
                Err(Error::TransportClosed(_))
            ));
            transport.close().await.unwrap();
        }
    }

    fn start_mock(startup_mode: &str) -> (tempfile::TempDir, Transport) {
        let (temp, mut config) = mock_config();
        config
            .env
            .insert("MOCK_CODEX_STARTUP_MODE".into(), startup_mode.into());
        let transport = Transport::start(&config).unwrap();
        (temp, transport)
    }

    async fn without_hanging<F: Future>(operation: F) -> F::Output {
        tokio::time::timeout(Duration::from_secs(10), operation)
            .await
            .expect("the operation hung")
    }

    fn turn_event(turn_id: &str) -> Notification {
        Notification::from_wire(
            "future".into(),
            json!({"threadId":"thread-1","turnId":turn_id}),
        )
    }

    fn turn_completed(turn_id: &str) -> Notification {
        Notification::from_wire(
            "turn/completed".into(),
            json!({
                "threadId":"thread-1",
                "turn":{"id":turn_id,"items":[],"status":"completed"}
            }),
        )
    }

    #[tokio::test]
    async fn every_call_fails_after_the_reader_has_stopped() {
        let (_temp, transport) = start_mock("");
        let blocked_write = json!({"text": "x".repeat(4_000_000)});
        let (garbage, blocked) = without_hanging(async {
            tokio::join!(
                transport.request_value("test/garbage", Some(json!({"seconds": 10}))),
                transport.request_value("model/list", Some(blocked_write)),
            )
        })
        .await;
        for result in [garbage, blocked] {
            assert!(matches!(result, Err(Error::TransportClosed(_))));
        }

        without_hanging(async {
            assert!(matches!(
                transport.request_value("model/list", None).await,
                Err(Error::TransportClosed(message)) if message.contains("invalid JSON-RPC line")
            ));
            for _ in 0..2 {
                assert!(matches!(
                    transport.next_global_notification().await,
                    Err(Error::TransportClosed(message))
                        if message.contains("invalid JSON-RPC line")
                ));
            }
            let request = transport.begin_turn_request("thread-1");
            assert!(matches!(
                request.subscribe("turn-1").receiver.recv().await,
                Some(Err(Error::TransportClosed(_)))
            ));
            assert!(matches!(
                transport.subscribe_login("login-1"),
                Err(Error::TransportClosed(_))
            ));
            transport.close().await.unwrap();
        })
        .await;
    }

    #[tokio::test]
    async fn a_reply_does_not_stop_reading_while_a_large_write_is_blocked() {
        let (_temp, transport) = start_mock("");
        let large = json!({"text": "x".repeat(4_000_000)});
        let (flood, models) = without_hanging(async {
            tokio::join!(
                transport.request_value("test/flood", None),
                transport.request_value("model/list", Some(large)),
            )
        })
        .await;
        flood.unwrap();
        models.unwrap();
        transport.close().await.unwrap();
    }

    #[tokio::test]
    async fn dropping_a_request_during_its_write_leaves_the_stream_intact() {
        let (_temp, transport) = start_mock("");
        let large = json!({"text": "x".repeat(4_000_000)});
        let pause = transport.request_value("test/pause", Some(json!({"seconds": 0.5})));
        let dropped = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            tokio::time::timeout(
                Duration::from_millis(100),
                transport.request_value("model/list", Some(large)),
            )
            .await
        };
        let (pause, dropped) = without_hanging(async { tokio::join!(pause, dropped) }).await;
        pause.unwrap();
        assert!(dropped.is_err());
        without_hanging(transport.request_value("model/list", None))
            .await
            .unwrap();
        transport.close().await.unwrap();
    }

    #[tokio::test]
    async fn close_does_not_wait_for_a_blocked_write() {
        let (_temp, transport) = start_mock("");
        let large = json!({"text": "x".repeat(4_000_000)});
        let blocked = async {
            tokio::join!(
                transport.request_value("test/pause", Some(json!({"seconds": 12}))),
                transport.request_value("model/list", Some(large)),
            )
        };
        let close = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            transport.close().await
        };
        let ((paused, blocked), closed) =
            without_hanging(async { tokio::join!(blocked, close) }).await;
        closed.unwrap();
        for result in [paused, blocked] {
            assert!(matches!(result, Err(Error::TransportClosed(_))));
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_the_client_closes_stdin_for_a_wrapped_process() {
        let temp = tempfile::tempdir().unwrap();
        let config = CodexConfig {
            launch_args_override: Some(vec![
                "sh".into(),
                "-c".into(),
                "(touch started; cat >/dev/null; touch finished); true".into(),
            ]),
            cwd: Some(temp.path().into()),
            ..CodexConfig::default()
        };
        let wait_for = |name| {
            let path = temp.path().join(name);
            without_hanging(async move {
                while !path.exists() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
        };
        let transport = Transport::start(&config).unwrap();
        wait_for("started").await;
        drop(transport);
        wait_for("finished").await;
    }

    #[tokio::test]
    async fn a_panicking_approval_handler_fails_the_waiting_calls() {
        let (_temp, mut config) = mock_config();
        config.approval_handler = Arc::new(|_, _| panic!("approval handler panicked"));
        let transport = Transport::start(&config).unwrap();
        assert!(matches!(
            without_hanging(transport.request_value("test/flood", None)).await,
            Err(Error::TransportClosed(_))
        ));
        transport.close().await.unwrap();
    }

    #[tokio::test]
    async fn stderr_that_is_not_utf8_is_still_drained() {
        let (_temp, transport) = start_mock("binary-stderr");
        without_hanging(transport.request_value("initialize", None))
            .await
            .unwrap();
        transport.close().await.unwrap();
    }

    #[tokio::test]
    async fn events_of_turns_nobody_follows_are_not_kept() {
        let (router, _global) = router();
        router.route_notification(turn_event("compaction"));
        router.route_notification(turn_completed("compaction"));
        assert!(router.turn_states.lock().unwrap().is_empty());

        let followed = router.subscribe_turn("turn-1", 0);
        router.route_notification(turn_event("turn-1"));
        assert!(
            router.turn_states.lock().unwrap()["turn-1"]
                .events
                .is_empty()
        );
        router.unsubscribe_turn("turn-1", followed.id);
        router.route_notification(turn_completed("turn-1"));
        assert!(router.turn_states.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_joining_handle_gets_a_turn_that_ended_before_it_subscribed() {
        let (router, _global) = router();
        let original = router.subscribe_turn("turn-1", 0);
        let cursors = router.begin_turn_request("thread-1");
        router.route_notification(turn_completed("turn-1"));
        router.unsubscribe_turn("turn-1", original.id);

        let cursor = cursors.get("turn-1").copied().unwrap_or(0);
        let joined = router.subscribe_turn("turn-1", cursor);
        router.end_turn_request("thread-1");
        let mut events = joined.receiver;
        assert_eq!(
            without_hanging(events.recv()).await.unwrap().unwrap(),
            turn_completed("turn-1")
        );
        router.unsubscribe_turn("turn-1", joined.id);
        assert!(router.turn_states.lock().unwrap().is_empty());
        assert!(router.turn_requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_turn_that_ended_before_the_failure_reaches_its_requester() {
        let (router, _global) = router();
        let cursors = router.begin_turn_request("thread-1");
        router.route_notification(turn_completed("turn-1"));
        router.fail_all("stopped");

        assert!(cursors.is_empty());
        let mut events = router.subscribe_turn("turn-1", 0).receiver;
        router.end_turn_request("thread-1");
        assert_eq!(
            events.recv().await.unwrap().unwrap(),
            turn_completed("turn-1")
        );
        assert!(matches!(
            events.recv().await,
            Some(Err(Error::TransportClosed(message))) if message == "stopped"
        ));
        assert!(router.turn_states.lock().unwrap().is_empty());
    }

    #[test]
    fn a_login_completed_during_its_subscription_is_not_lost() {
        let completed = Notification::from_wire(
            "account/login/completed".into(),
            json!({"error":null,"loginId":"login-1","success":true}),
        );
        for _ in 0..20_000 {
            let (router, _global) = router();
            let start = std::sync::Barrier::new(2);
            let mut events = std::thread::scope(|scope| {
                scope.spawn(|| {
                    start.wait();
                    router.route_notification(completed.clone());
                });
                start.wait();
                router.subscribe_login("login-1").unwrap()
            });
            assert!(events.try_recv().is_ok(), "the completion was lost");
        }
    }
}
