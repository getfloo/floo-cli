//! `floo sandboxes shell`: this terminal, in a sandbox.
//!
//! What is typed goes there as it is, Ctrl-C and arrow keys too, and what it prints comes
//! back as it is. floo's API takes both as plain calls, so there is no socket to keep open.

use std::io::{IsTerminal, Read, Write};
use std::process;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::Value;

use crate::errors::{ErrorCode, FlooApiError};
use crate::output;

use super::sandboxes::{call, RESTARTING, RESTART_PAUSE, RESTART_WAIT};

/// How long a read, or a close, is made again while this computer cannot reach floo.
const OFFLINE_WAIT: Duration = Duration::from_secs(60);
/// The least time between two reads. An org has 1,200 API calls a minute, and a program that
/// prints without end must leave room for what is typed.
const READ_PAUSE: Duration = Duration::from_millis(100);
/// How often the window is measured, to tell the sandbox when it changes.
const SIZE_PAUSE: Duration = Duration::from_millis(500);

/// Open a terminal in a sandbox and exit with the exit code of what ran in it.
pub fn shell(sandbox_id: &str, command: &[String], workdir: Option<&str>, timeout: u64) {
    if output::is_json_mode() || !std::io::stdin().is_terminal() {
        output::error(
            "`floo sandboxes shell` needs a terminal to type in.",
            &ErrorCode::InvalidFormat,
            Some("To run one command from a script: floo sandboxes exec SANDBOX_ID -- COMMAND"),
        );
        process::exit(1);
    }
    let mut size = terminal::size();
    let mut body = serde_json::json!({
        "rows": size.0, "columns": size.1, "workdir": workdir, "timeout": timeout,
    });
    if !command.is_empty() {
        body["command"] = serde_json::json!(command);
    }
    let opened = call(|client| client.open_sandbox_terminal(sandbox_id, &body));
    let Some(id) = opened.get("id").and_then(Value::as_str) else {
        process::exit(show(&opened).unwrap_or(1)); // it ended at once
    };

    let client = Arc::new(super::init_client(None));
    let path = format!("/v1/orgs/sandboxes/{sandbox_id}/terminals/{id}");
    let raw = terminal::Raw::enter();
    let (typed, keys) = channel::<Vec<u8>>();
    thread::spawn(move || {
        let mut buffer = [0; 4096];
        while let Ok(count @ 1..) = std::io::stdin().read(&mut buffer) {
            if typed.send(buffer[..count].to_vec()).is_err() {
                return;
            }
        }
        // `typed` drops here: the window closed.
    });
    let (sender, sent_to) = (Arc::clone(&client), path.clone());
    thread::spawn(move || {
        let mut held = Vec::new();
        loop {
            match keys.recv_timeout(SIZE_PAUSE) {
                Ok(first) => {
                    held.extend(first);
                    held.extend(keys.try_iter().flatten()); // typed during the last call
                    let text = take_text(&mut held);
                    let input = serde_json::json!({ "data": text });
                    if !text.is_empty()
                        && again(Duration::ZERO, || sender.type_in_terminal(&sent_to, &input))
                            .is_err()
                    {
                        eprint!("\x07"); // a bell: what was typed did not get there
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    // The read below ends with it. An open terminal is billed, and closing
                    // one twice harms nothing.
                    let _ = again(OFFLINE_WAIT, || sender.close_terminal(&sent_to));
                    return;
                }
            }
            let now = terminal::size();
            if now != size && sender.resize_terminal(&sent_to, now).is_ok() {
                size = now;
            }
        }
    });

    let mut answer = opened;
    let ended = loop {
        if let Some(code) = show(&answer) {
            break Ok(code);
        }
        let after = answer.get("after").and_then(Value::as_u64).unwrap_or(0);
        let asked = Instant::now();
        answer = match again(OFFLINE_WAIT, || client.read_terminal(&path, after)) {
            Ok(answer) => answer,
            Err(e) => break Err(e),
        };
        thread::sleep(READ_PAUSE.saturating_sub(asked.elapsed()));
    };
    drop(raw);
    match ended {
        Ok(code) => process::exit(code),
        Err(e) => {
            // An open terminal keeps its machine attached, and billed.
            let _ = again(Duration::ZERO, || client.close_terminal(&path));
            output::error(&e.message, &ErrorCode::from_api(&e.code), None);
            process::exit(1);
        }
    }
}

/// Print what a terminal answered, and return its exit code once it ended.
fn show(answer: &Value) -> Option<i32> {
    let data = answer.get("data").and_then(Value::as_str).unwrap_or("");
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(&bytes).and_then(|()| stdout.flush());
    }
    let ended = answer.get("ended").and_then(Value::as_bool) == Some(true);
    let code = answer.get("exit_code").and_then(Value::as_i64).unwrap_or(1);
    ended.then(|| i32::try_from(code.rem_euclid(256)).unwrap_or(1))
}

/// Make a call again while floo says it was not made, and for `offline` while it could not be
/// reached: what was typed asks for none, since it may have got there.
fn again<T>(
    offline: Duration,
    request: impl Fn() -> Result<T, FlooApiError>,
) -> Result<T, FlooApiError> {
    let started = Instant::now();
    loop {
        let error = match request() {
            Ok(value) => return Ok(value),
            Err(e) => e,
        };
        let wait = match error.status_code {
            0 => offline,
            429 => RESTART_WAIT,
            _ if error.code == RESTARTING => RESTART_WAIT,
            _ => Duration::ZERO,
        };
        if started.elapsed() >= wait {
            return Err(error);
        }
        thread::sleep(RESTART_PAUSE);
    }
}

/// Take the text typed so far, leaving a character whose last bytes are still to come.
fn take_text(held: &mut Vec<u8>) -> String {
    let whole = match std::str::from_utf8(held) {
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        _ => held.len(),
    };
    let text: Vec<u8> = held.drain(..whole).collect();
    String::from_utf8_lossy(&text).into_owned()
}

#[cfg(unix)]
mod terminal {
    use std::mem::MaybeUninit;

    /// This terminal passing on each key as it is typed, until it is dropped.
    pub struct Raw(libc::termios);

    impl Raw {
        pub fn enter() -> Option<Self> {
            let mut before = MaybeUninit::uninit();
            // SAFETY: tcgetattr fills `before` when it answers 0, and only then is it read.
            unsafe {
                if libc::tcgetattr(libc::STDIN_FILENO, before.as_mut_ptr()) != 0 {
                    return None;
                }
                let before = before.assume_init();
                let mut raw = before;
                libc::cfmakeraw(&mut raw);
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw);
                // A closed window ends the read of what is typed, which closes the terminal.
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
                Some(Self(before))
            }
        }
    }

    impl Drop for Raw {
        fn drop(&mut self) {
            // SAFETY: these are the settings this terminal had.
            unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.0) };
        }
    }

    /// This terminal's rows and columns.
    pub fn size() -> (u16, u16) {
        // SAFETY: the kernel fills a winsize, which is four plain numbers.
        let window = unsafe {
            let mut window: libc::winsize = std::mem::zeroed();
            libc::ioctl(libc::STDIN_FILENO, libc::TIOCGWINSZ, &mut window);
            window
        };
        match (window.ws_row, window.ws_col) {
            (0, _) | (_, 0) => (24, 80),
            size => size,
        }
    }
}

#[cfg(not(unix))]
mod terminal {
    use crate::errors::ErrorCode;
    use crate::output;

    pub struct Raw;

    impl Raw {
        pub fn enter() -> Option<Self> {
            None
        }
    }

    /// Exits: a Windows console's keys are not passed on yet.
    pub fn size() -> (u16, u16) {
        output::error(
            "`floo sandboxes shell` does not run on Windows yet.",
            &ErrorCode::InvalidFormat,
            Some("Run it in WSL, or run one command: floo sandboxes exec SANDBOX_ID -- COMMAND"),
        );
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::take_text;

    #[test]
    fn a_character_cut_between_two_reads_is_sent_whole() {
        let mut held = "né".as_bytes()[..2].to_vec();
        assert_eq!(take_text(&mut held), "n");
        held.push("é".as_bytes()[1]);
        assert_eq!(take_text(&mut held), "é");
        assert!(held.is_empty());
    }
}
