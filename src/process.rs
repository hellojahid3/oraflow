use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};

use crate::secret::Secret;

#[derive(Debug)]
pub struct Outcome {
    pub code: Option<i32>,
    pub cancelled: bool,
    pub timed_out: bool,
    pub lines: Vec<String>,
}

/**
 * Stops the child when this function returns early.
 */
struct Guard(Child);

impl Drop for Guard {
    /**
     * End the child and wait for it.
     */
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/**
 * Run to completion. `input` goes through stdin and is never logged.
 * A separate thread writes the input, so a full output pipe cannot block it. A pipe that another
 * process keeps open is given up five seconds after the child has ended.
 */
pub fn run(
    command: &mut Command,
    input: Option<Secret>,
    timeout: Option<Duration>,
    cancel: &AtomicBool,
    on_line: &mut dyn FnMut(&str),
) -> Result<Outcome> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let program = command.get_program().to_string_lossy().to_string();
    let started = Instant::now();
    let child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("Cannot start {program}"))?;
    let mut guard = Guard(child);

    let stdin = guard.0.stdin.take();
    thread::spawn(move || {
        if let (Some(mut pipe), Some(secret)) = (stdin, input) {
            let _ = pipe.write_all(secret.expose().as_bytes());
        }
    });
    let (tx, rx) = mpsc::channel();
    read_lines(guard.0.stdout.take(), tx.clone());
    read_lines(guard.0.stderr.take(), tx);

    let mut lines = Vec::new();
    let (mut cancelled, mut timed_out, mut exited) = (false, false, None);
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => {
                on_line(&line);
                lines.push(line);
            }
            Err(RecvTimeoutError::Timeout)
                if exited.is_some_and(|at: Instant| at.elapsed() > Duration::from_secs(5)) =>
            {
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if !cancelled && !timed_out {
            cancelled = cancel.load(Ordering::SeqCst);
            timed_out = !cancelled && timeout.is_some_and(|limit| started.elapsed() > limit);
            if cancelled || timed_out {
                let _ = guard.0.kill();
            }
        }
        if exited.is_none() && guard.0.try_wait()?.is_some() {
            exited = Some(Instant::now());
        }
    }
    let status = guard.0.wait().map_err(|error| anyhow!("Lost contact with {program}: {error}"))?;
    Ok(Outcome { code: status.code(), cancelled, timed_out, lines })
}

/**
 * Send each line of a stream to `tx` from its own thread.
 */
fn read_lines(stream: Option<impl Read + Send + 'static>, tx: Sender<String>) {
    let Some(stream) = stream else { return };
    thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut buffer = Vec::new();
        while reader.read_until(b'\n', &mut buffer).is_ok_and(|n| n > 0) {
            let line = String::from_utf8_lossy(&buffer);
            if tx.send(line.trim_end_matches(['\r', '\n']).to_string()).is_err() {
                break;
            }
            buffer.clear();
        }
    });
}
