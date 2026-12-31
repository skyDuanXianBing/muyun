//! One private NDJSON process per page. No display text enters argv or logs.
use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Stdio},
    sync::mpsc::{self, Receiver},
};
const MAX: u64 = 16 * 1024 * 1024;
fn down() -> Value {
    error("unavailable")
}
fn reap(child: &mut Child) {
    for _ in 0..20 {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
}
pub(super) fn inspect(launch: &Launch, args: &[&str]) -> Response {
    inspect_input(launch, args, None)
}
pub(super) fn inspect_input(launch: &Launch, args: &[&str], input: Option<Value>) -> Response {
    let mut cmd = launch.helper(args);
    if input.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd.spawn().map_err(|_| down())?;
    if let Some(input) = input {
        let stdin = child.stdin.take().ok_or_else(down)?;
        std::thread::spawn(move || {
            let _ = serde_json::to_writer(stdin, &input);
        });
    }
    let out = child.stdout.take().ok_or_else(down)?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if out.take(MAX).read_to_end(&mut bytes).is_ok() {
            let _ = tx.send(bytes);
        }
    });
    // Only the startup helper may wait for another GUI launch or a cold daemon.
    let timeout = if args == ["desktop-start"] { 19 } else { 3 };
    let data = rx.recv_timeout(Duration::from_secs(timeout));
    reap(&mut child);
    serde_json::from_slice(&data.map_err(|_| down())?).map_err(|_| down())
}
pub(super) struct Pipe {
    child: Child,
    input: Option<ChildStdin>,
    output: Receiver<Value>,
    serial: u64,
    pending: HashMap<String, mpsc::SyncSender<Response>>,
    pub dead: bool,
    pub events: Vec<Value>,
}
impl Drop for Pipe {
    fn drop(&mut self) {
        drop(self.input.take());
        reap(&mut self.child)
    }
}
impl Pipe {
    pub fn spawn(launch: &Launch) -> Result<Self, Value> {
        let mut child = launch
            .helper(&["desktop-reader"])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| down())?;
        let input = child.stdin.take();
        let mut output = BufReader::new(child.stdout.take().ok_or_else(down)?);
        let (tx, rx) = mpsc::sync_channel(32);
        std::thread::spawn(move || loop {
            let mut line = Vec::new();
            if (&mut output)
                .take(MAX)
                .read_until(b'\n', &mut line)
                .is_err()
                || !line.ends_with(b"\n")
            {
                break;
            }
            let Ok(value) = serde_json::from_slice(&line) else {
                break;
            };
            if tx.send(value).is_err() {
                break;
            }
        });
        Ok(Self {
            child,
            input,
            output: rx,
            serial: 0,
            pending: HashMap::new(),
            dead: false,
            events: vec![],
        })
    }
    pub fn collect(&mut self) {
        for _ in 0..32 {
            match self.output.try_recv() {
                Ok(mut v) => {
                    if !self.route(&mut v) {
                        self.dead = true;
                        break;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                _ => {
                    self.dead = true;
                    break;
                }
            }
        }
    }
    // List replies can arrive either in collect() or in the middle of a
    // synchronous open. Only a registered ID may bypass the usual order.
    fn route(&mut self, v: &mut Value) -> bool {
        if v.get("event").is_some() && self.events.len() < 256 {
            self.events.push(v.take());
            return true;
        }
        let Some(tx) = v["id"].as_str().and_then(|id| self.pending.remove(id)) else {
            return false;
        };
        let _ = tx.try_send(reply(v.take()));
        true
    }
    pub fn begin(&mut self, method: &str, params: Value) -> Result<Receiver<Response>, Value> {
        if self.pending.len() >= 64 {
            return Err(error("busy"));
        }
        let id = self.send(method, params)?;
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending.insert(id, tx);
        Ok(rx)
    }
    fn send(&mut self, method: &str, params: Value) -> Result<String, Value> {
        if self.dead {
            return Err(down());
        }
        self.dead = true;
        self.serial += 1;
        let id = self.serial.to_string();
        let mut request = serde_json::to_vec(&json!({"id":id,"method":method,"params":params}))
            .map_err(|_| down())?;
        request.push(b'\n');
        self.input
            .as_mut()
            .ok_or_else(down)?
            .write_all(&request)
            .map_err(|_| down())?;
        self.dead = false;
        Ok(id)
    }
    pub fn call(&mut self, method: &str, params: Value) -> Response {
        let id = self.send(method, params)?;
        self.dead = true;
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            let mut value = self
                .output
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|e| {
                    if e == mpsc::RecvTimeoutError::Timeout {
                        error("timeout")
                    } else {
                        down()
                    }
                })?;
            if self.route(&mut value) {
                continue;
            }
            if value["id"] != id {
                return Err(down());
            }
            self.dead = false;
            return reply(value);
        }
    }
}
fn reply(mut value: Value) -> Response {
    if value["ok"] == true {
        Ok(value["result"].take())
    } else {
        Err(error(
            value["error"]["code"].as_str().unwrap_or("unavailable"),
        ))
    }
}
