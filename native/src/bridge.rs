//! Starts the Node mail service (`src/sidecar/index.ts`) and talks to it over its stdin and stdout,
//! one JSON message per line. See that file for the protocol.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

use anyhow::{Context as _, Result, anyhow};
use futures::channel::{mpsc, oneshot};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// An error the mail service reported, already worded for people.
#[derive(Clone, Debug, Deserialize)]
pub struct AppError {
    pub message: String,
    /// What went wrong, for the errors the shell handles differently, such as
    /// `incompatible_store`.
    #[serde(default)]
    pub code: Option<String>,
}

impl AppError {
    fn new(message: &str) -> Self {
        Self {
            message: message.into(),
            code: None,
        }
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppError {}

/// Something the mail service sent without being asked.
#[derive(Debug)]
pub enum Notice {
    Ready,
    Event(Value),
    /// New mail the shell may show in Notification Center.
    Notification {
        title: String,
        body: String,
    },
    Fatal(String),
    Exited,
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, AppError>>>>>;

pub struct Bridge {
    /// Lines for the writer thread, which owns the service's stdin. Writing there could block
    /// on a full pipe while the service is busy, and requests come from the UI thread.
    lines: Mutex<Option<std::sync::mpsc::Sender<String>>>,
    child: Mutex<Child>,
    next_id: AtomicU64,
    pending: Pending,
}

pub struct SidecarConfig {
    pub node: PathBuf,
    pub script: PathBuf,
    pub user_data_dir: PathBuf,
    pub version: String,
    /// The app bundle's `Contents/Resources`, which holds the license files, when the shell runs
    /// from a bundle.
    pub resources: Option<PathBuf>,
}

impl Bridge {
    pub fn start(config: SidecarConfig) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<Notice>)> {
        let mut child = Command::new(&config.node)
            .arg(&config.script)
            .env("FLUXMAIL_DESKTOP_USER_DATA_DIR", &config.user_data_dir)
            .env("FLUXMAIL_DESKTOP_VERSION", &config.version)
            .env(
                "FLUXMAIL_DESKTOP_RESOURCES_PATH",
                config.resources.as_deref().unwrap_or(Path::new("")),
            )
            // Like a packaged Electron app, a release build ignores the fake-mail switch.
            .env(
                "FLUXMAIL_DESKTOP_PACKAGED",
                if cfg!(debug_assertions) { "0" } else { "1" },
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| {
                format!(
                    "could not start the mail service with {}",
                    config.node.display()
                )
            })?;
        let stdin = child
            .stdin
            .take()
            .context("the mail service has no stdin")?;
        let stdout = child
            .stdout
            .take()
            .context("the mail service has no stdout")?;
        let pending: Pending = Arc::default();
        let (notices, receiver) = mpsc::unbounded();

        let (lines, queued) = std::sync::mpsc::channel::<String>();
        thread::Builder::new()
            .name("fluxmail-sidecar-writer".into())
            .spawn(move || {
                let mut stdin = stdin;
                // Ends when the bridge stops sending, which closes stdin. A failed write means
                // the service has exited, and the reader then fails every waiting request.
                for line in queued {
                    if let Err(error) = writeln!(stdin, "{line}").and_then(|()| stdin.flush()) {
                        log::warn!("could not write to the mail service: {error}");
                        break;
                    }
                }
            })?;

        let reader_pending = pending.clone();
        thread::Builder::new()
            .name("fluxmail-sidecar".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    if let Some(notice) = route(&line, &reader_pending)
                        && notices.unbounded_send(notice).is_err()
                    {
                        break;
                    }
                }
                // Anything still waiting will never get an answer.
                for (_, sender) in reader_pending.lock().unwrap().drain() {
                    sender
                        .send(Err(AppError::new("The mail service stopped.")))
                        .ok();
                }
                notices.unbounded_send(Notice::Exited).ok();
            })?;

        Ok((
            Arc::new(Self {
                lines: Mutex::new(Some(lines)),
                child: Mutex::new(child),
                next_id: AtomicU64::new(1),
                pending,
            }),
            receiver,
        ))
    }

    /// Sends a request, named by its `IPC` channel in `src/shared/contracts.ts`.
    pub fn request<T: DeserializeOwned + 'static>(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<T>> + 'static {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, sender);
        let message = json!({ "id": id, "method": method, "params": params });
        let sent = self.write_line(&message.to_string());
        if sent.is_err() {
            self.pending.lock().unwrap().remove(&id);
        }
        async move {
            sent?;
            let value = receiver
                .await
                .map_err(|_| anyhow!("The mail service stopped."))??;
            serde_json::from_value(value).context("the mail service sent an unexpected reply")
        }
    }

    fn write_line(&self, line: &str) -> Result<()> {
        self.lines
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|lines| lines.send(line.to_owned()).ok())
            .ok_or_else(|| anyhow!("The mail service stopped."))
    }

    /// Closes stdin once the lines already sent are written, which tells the service to save
    /// its state and exit, then waits for it.
    pub fn shutdown(&self) {
        self.lines.lock().unwrap().take();
        let mut child = self.child.lock().unwrap();
        for _ in 0..50 {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(std::time::Duration::from_millis(100));
        }
        child.kill().ok();
        child.wait().ok();
    }
}

fn route(line: &str, pending: &Pending) -> Option<Notice> {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        log::warn!("the mail service wrote a line that isn't JSON");
        return None;
    };
    if let Some(id) = message.get("id").and_then(Value::as_u64) {
        let sender = pending.lock().unwrap().remove(&id)?;
        let result = match message.get("error") {
            Some(error) => Err(serde_json::from_value(error.clone())
                .unwrap_or_else(|_| AppError::new("Fluxmail could not complete that request."))),
            None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
        };
        sender.send(result).ok();
        return None;
    }
    if message.get("ready").is_some() {
        return Some(Notice::Ready);
    }
    if let Some(event) = message.get("event") {
        return Some(Notice::Event(event.clone()));
    }
    if let Some(notification) = message.get("notification") {
        let text = |key: &str| {
            notification
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        return Some(Notice::Notification {
            title: text("title"),
            body: text("body"),
        });
    }
    if let Some(fatal) = message.get("fatal") {
        let error: AppError = serde_json::from_value(fatal.clone()).ok()?;
        return Some(Notice::Fatal(error.message));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route_line(line: &str) -> Option<Notice> {
        route(line, &Pending::default())
    }

    #[test]
    fn routes_notices() {
        assert!(matches!(
            route_line(r#"{"ready":true}"#),
            Some(Notice::Ready)
        ));
        assert!(matches!(
            route_line(r#"{"event":{"type":"cache-changed"}}"#),
            Some(Notice::Event(event)) if event["type"] == "cache-changed"
        ));
        assert!(matches!(
            route_line(r#"{"notification":{"title":"Lena Ortiz","body":"Brand refresh"}}"#),
            Some(Notice::Notification { title, body }) if title == "Lena Ortiz" && body == "Brand refresh"
        ));
        assert!(matches!(
            route_line(r#"{"fatal":{"message":"The mail store is newer than this app."}}"#),
            Some(Notice::Fatal(message)) if message == "The mail store is newer than this app."
        ));
        assert!(route_line("not json").is_none());
    }

    #[test]
    fn answers_the_request_with_its_id() {
        let pending = Pending::default();
        let (sender, mut receiver) = oneshot::channel();
        pending.lock().unwrap().insert(7, sender);
        assert!(route(r#"{"id":7,"result":{"ok":true}}"#, &pending).is_none());
        let result = receiver.try_recv().unwrap().unwrap().unwrap();
        assert_eq!(result["ok"], true);
        assert!(pending.lock().unwrap().is_empty());
    }
}
