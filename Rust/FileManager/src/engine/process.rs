// engine/process.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Runs `7zz` and watches it until it ends.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use super::error::{classify, every_item_refused, summarize};
use super::{Entry, Error, Password, Result};

/// Lets another thread stop an operation.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }
}

/// How `7zz` ended.
pub struct Outcome {
    pub code: Option<i32>,
    pub stderr: String,
    password_given: bool,
}

impl Outcome {
    /// Returns the warnings, which are empty when everything went well.
    pub fn into_result(self) -> Result<String> {
        match self.code {
            Some(0 | 1) => Ok(summarize(&self.stderr)),
            code => Err(classify(code, &self.stderr, self.password_given)),
        }
    }

    /// Like [`Outcome::into_result`], for a command that read the contents of `entries`.
    pub fn into_items_result<'a>(self, entries: impl Iterator<Item = &'a Entry>) -> Result<String> {
        let stderr = self.stderr.clone();
        match self.into_result() {
            Err(Error::WrongPasswordOrDamaged(_))
                if every_item_refused(
                    &stderr,
                    entries.filter(|entry| entry.encrypted && !entry.is_dir).count(),
                ) =>
            {
                Err(Error::WrongPassword)
            }
            result => result,
        }
    }
}

/// Kills and collects the child if this thread leaves early, so none is ever left behind.
struct Guard(Child);

impl Drop for Guard {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// Runs `program` and passes its standard output to `on_output` as it arrives.
pub fn run(
    program: &Path,
    args: &[OsString],
    password: Option<&Password>,
    cancel: &CancelToken,
    on_output: impl FnMut(&[u8]),
) -> Result<Outcome> {
    run_in(None, program, args, password, cancel, on_output)
}

/// Like [`run`], with another current directory. Then all paths must be absolute.
pub fn run_in(
    dir: Option<&Path>,
    program: &Path,
    args: &[OsString],
    password: Option<&Password>,
    cancel: &CancelToken,
    mut on_output: impl FnMut(&[u8]),
) -> Result<Outcome> {
    /// 7zz looks at a signal only between blocks of data, so it gets a moment to end.
    const PATIENCE: Duration = Duration::from_secs(2);
    /// Enough for a line about each of several hundred thousand items.
    const MAX_STDERR: usize = 1 << 26;

    cancel.check()?;
    let mut command = Command::new(program);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let child = command
        .args(args)
        // An app started from the Finder has no locale, and 7zz needs one to read names.
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(if password.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(Error::Start)?;
    let mut child = Guard(child);

    if let (Some(password), Some(mut stdin)) = (password, child.0.stdin.take()) {
        // The text fits in the pipe, so this does not wait. 7zz can end without reading it,
        // for example when the archive is not encrypted. That is not an error.
        let _ = stdin.write_all(format!("{}\n", password.as_str()).as_bytes());
    }

    let mut stdout = child.0.stdout.take().expect("stdout is piped");
    let mut stderr = child.0.stderr.take().expect("stderr is piped");
    let errors = thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buffer = [0; 8192];
        // Keep reading after the limit, or 7zz would wait for room in the pipe.
        while let Ok(count @ 1..) = stderr.read(&mut buffer) {
            let room = MAX_STDERR.saturating_sub(kept.len());
            kept.extend_from_slice(&buffer[..count.min(room)]);
        }
        String::from_utf8_lossy(&kept).into_owned()
    });
    let (sender, receiver) = sync_channel::<Vec<u8>>(16);
    thread::spawn(move || {
        let mut buffer = vec![0; 64 * 1024];
        while let Ok(count @ 1..) = stdout.read(&mut buffer) {
            if sender.send(buffer[..count].to_vec()).is_err() {
                break;
            }
        }
    });

    let mut asked_to_stop: Option<Instant> = None;
    loop {
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(_) if asked_to_stop.is_some() => {}
            Ok(bytes) => on_output(&bytes),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        match asked_to_stop {
            None if cancel.is_cancelled() => {
                // SAFETY: the child is not collected yet, so its process id is still its own.
                unsafe { libc::kill(child.0.id() as libc::pid_t, libc::SIGTERM) };
                asked_to_stop = Some(Instant::now());
            }
            Some(since) if since.elapsed() > PATIENCE => {
                let _ = child.0.kill();
            }
            _ => {}
        }
    }
    let status = child.0.wait().map_err(Error::Start)?;
    let stderr = errors.join().unwrap_or_default();
    cancel.check()?;
    Ok(Outcome { code: status.code(), stderr, password_given: password.is_some() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str, password: Option<&Password>, cancel: &CancelToken) -> Result<String> {
        let mut out = Vec::new();
        let args = ["-c".into(), script.into()];
        let outcome =
            run(Path::new("/bin/sh"), &args, password, cancel, |b| out.extend_from_slice(b))?;
        outcome.into_result()?;
        Ok(String::from_utf8(out).unwrap())
    }

    #[test]
    fn password_goes_to_the_standard_input_only() {
        let password = Password::new("sénha \"x").unwrap();
        let script = "read -r line; echo \"$line\"; ps -o args= -p $$";
        let out = shell(script, Some(&password), &CancelToken::default()).unwrap();
        let (first, args) = out.split_once('\n').unwrap();
        assert_eq!(first, "sénha \"x");
        assert!(!args.contains("sénha"));
        assert_eq!(format!("{password:?}"), "Password(hidden)");
    }

    #[test]
    fn unread_password_and_large_output() {
        let password = Password::new("x").unwrap();
        let script = "exec 0<&-; head -c 3000000 /dev/zero; head -c 3000000 /dev/zero >&2";
        let out = shell(script, Some(&password), &CancelToken::default()).unwrap();
        assert_eq!(out.len(), 3_000_000);
    }

    #[test]
    fn cancel_stops_a_process_that_ignores_the_signal() {
        let cancel = CancelToken::default();
        let other = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            other.cancel();
        });
        let start = Instant::now();
        let script = "trap '' TERM; while :; do :; done";
        assert!(matches!(shell(script, None, &cancel), Err(Error::Cancelled)));
        assert!(start.elapsed() < Duration::from_secs(6));
    }

    #[test]
    fn missing_program() {
        let result = run(Path::new("/nonexistent/7zz"), &[], None, &CancelToken::default(), |_| {});
        assert!(matches!(result, Err(Error::Start(_))));
    }

    #[test]
    fn invalid_passwords() {
        for text in ["", "a\nb", "a\0b"] {
            assert!(matches!(Password::new(text), Err(Error::InvalidPassword)));
        }
    }
}
