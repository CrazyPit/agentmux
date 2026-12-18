//! Runs an agent's program: feeds it, reads it, and makes sure nothing of it stays behind.
//!
//! An agent starts children of its own. So it gets a process group, and the whole group is killed.

use std::io::{self, BufRead as _, BufReader, Read, Write as _};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rustix::process::{Pid, Signal as Kill, kill_process_group};
use tracing::{debug, warn};

use crate::drivers::{Reader, Signal};
use crate::{Event, Sink};

/// How long an agent may go on after its last word. It saves what it wants to save in that time.
const GOODBYE: Duration = Duration::from_secs(5);

/// How often we look whether a program has ended.
const LOOK: Duration = Duration::from_millis(10);

/// How much of the complaints on the standard error is kept: the end, where the reason stands.
const COMPLAINT_BYTES: usize = 4096;

/// How long to wait for the rest of the complaints. A child that lives on could hold them open.
const COMPLAINT_TIME: Duration = Duration::from_millis(300);

/// A running answer. Dropping it lets the agent finish.
///
/// The agent is a program of its own and outlives the application that started it. Codex without a
/// network tries again for ever. So an application that ends calls [`cancel`](Self::cancel) first.
#[derive(Debug, Clone)]
pub struct Handle {
    process: Arc<Mutex<Process>>,
}

impl Handle {
    /// Stops the agent. The sink then gets [`Event::Cancelled`], unless the answer ended first.
    pub fn cancel(&self) {
        let mut process = self.process.lock();
        process.is_cancelled = true;
        process.kill();
    }
}

#[derive(Debug)]
struct Process {
    child: Child,
    /// Set once the system has told us of the end. From then on the number of the process may belong to
    /// another one, and nothing may be killed by it.
    exit: Option<ExitStatus>,
    is_cancelled: bool,
}

impl Process {
    fn look(&mut self) -> Option<ExitStatus> {
        if self.exit.is_none() {
            self.exit = self.child.try_wait().unwrap_or_else(|error| {
                warn!(%error, "cannot ask about the agent's process");
                None
            });
        }
        self.exit
    }

    fn kill(&mut self) {
        if self.look().is_none()
            && let Err(error) = kill_process_group(Pid::from_child(&self.child), Kill::KILL)
        {
            warn!(%error, "cannot kill the agent");
        }
    }
}

/// Starts the program and the threads that serve it.
pub(crate) fn start(
    command: &mut Command,
    input: String,
    reader: Reader,
    sink: Box<dyn Sink>,
) -> io::Result<Handle> {
    let mut child = spawn(command.stdin(Stdio::piped()))?;
    let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    let handle = Handle {
        process: Arc::new(Mutex::new(Process {
            child,
            exit: None,
            is_cancelled: false,
        })),
    };
    let served = (|| {
        let (Some(stdin), Some(stdout), Some(stderr)) = pipes else {
            return Err(io::Error::other("a pipe is missing"));
        };
        in_background(move || feed(stdin, &input))?;
        let complaints = complaints(stderr)?;
        let process = Arc::clone(&handle.process);
        in_background(move || {
            let last = answer(stdout, reader, &complaints, &process, &*sink);
            sink.emit(last);
            say_goodbye(&process, GOODBYE);
        })
    })();
    if served.is_err() {
        handle.cancel();
    }
    served.map(|()| handle)
}

/// What a short-lived program printed.
pub(crate) struct Output {
    pub(crate) text: String,
    /// The end of its standard error, if there was any.
    pub(crate) complaint: Option<String>,
}

/// Runs a program to its end, but no longer than `limit`.
pub(crate) fn output_of(command: &mut Command, limit: Duration) -> io::Result<Output> {
    let mut child = spawn(command.stdin(Stdio::null()))?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let process = Mutex::new(Process {
        child,
        exit: None,
        is_cancelled: false,
    });
    let (Some(mut stdout), Some(stderr)) = (stdout, stderr) else {
        return Err(io::Error::other("a pipe is missing"));
    };
    let complaints = complaints(stderr)?;
    let (sender, text) = mpsc::channel();
    in_background(move || {
        let mut bytes = Vec::new();
        let read = stdout.read_to_end(&mut bytes);
        let text = read.map(|_length| String::from_utf8_lossy(&bytes).into_owned());
        // Nobody listens when the time is up.
        let _too_late = sender.send(text);
    })?;
    let text = text.recv_timeout(limit);
    say_goodbye(&process, Duration::ZERO);
    let text = text.map_err(|_no_answer| io::Error::from(io::ErrorKind::TimedOut))??;
    Ok(Output {
        text,
        complaint: complaint(&complaints),
    })
}

fn spawn(command: &mut Command) -> io::Result<Child> {
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
}

fn in_background(work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let thread = thread::Builder::new().name("agentmux".to_owned());
    thread.spawn(work).map(drop)
}

/// In its own thread, because an agent may talk before it has read everything. With both in one thread
/// each would wait for the other.
fn feed(mut stdin: ChildStdin, input: &str) {
    if let Err(error) = stdin.write_all(input.as_bytes()) {
        // It ended early. Why, it says elsewhere.
        debug!(%error, "the agent did not read its input");
    }
}

/// Collects the end of the standard error.
fn complaints(mut stderr: impl Read + Send + 'static) -> io::Result<Receiver<String>> {
    let (sender, receiver) = mpsc::channel();
    in_background(move || {
        let mut kept = Vec::new();
        let mut part = [0; 1024];
        while let Ok(length @ 1..) = stderr.read(&mut part) {
            kept.extend(part.iter().take(length));
            let surplus = kept.len().saturating_sub(COMPLAINT_BYTES);
            kept.drain(..surplus);
        }
        // Nobody asks for the complaints of an agent that answered.
        let _unused = sender.send(String::from_utf8_lossy(&kept).trim().to_owned());
    })?;
    Ok(receiver)
}

fn complaint(complaints: &Receiver<String>) -> Option<String> {
    let text = complaints.recv_timeout(COMPLAINT_TIME).ok()?;
    (!text.is_empty()).then_some(text)
}

/// Passes the answer on, and returns the last event.
fn answer(
    stdout: impl Read,
    mut reader: Reader,
    complaints: &Receiver<String>,
    process: &Mutex<Process>,
    sink: &dyn Sink,
) -> Event {
    let started = Instant::now();
    let mut trouble = None;
    let signals = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .flat_map(|line| reader(&line));
    for signal in signals {
        if process.lock().is_cancelled {
            break;
        }
        match signal {
            Signal::Text(text) => {
                debug!(bytes = text.len(), elapsed = ?started.elapsed(), "a piece of the answer");
                sink.emit(Event::Chunk { text });
            }
            Signal::Retrying(reason) => {
                trouble = Some(reason.clone());
                sink.emit(Event::Retrying { reason });
            }
            Signal::Finished => return last_event(process, Event::Done),
            Signal::Failed(message) => return last_event(process, Event::Error { message }),
        }
    }
    let reason = trouble.or_else(|| complaint(complaints));
    let message =
        reason.unwrap_or_else(|| "the agent stopped in the middle of its answer".to_owned());
    last_event(process, Event::Error { message })
}

fn last_event(process: &Mutex<Process>, event: Event) -> Event {
    if process.lock().is_cancelled {
        Event::Cancelled
    } else {
        event
    }
}

/// Waits for the program to end by itself, and ends it when it does not. Without this the system would
/// keep a record of every agent that ever ran.
fn say_goodbye(process: &Mutex<Process>, patience: Duration) {
    let started = Instant::now();
    while process.lock().look().is_none() {
        if started.elapsed() >= patience {
            process.lock().kill();
        }
        thread::sleep(LOOK);
    }
}
