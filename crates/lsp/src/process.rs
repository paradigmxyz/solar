//! Runs external commands with a deadline.

use std::{
    io,
    process::{Output, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    time,
};

#[derive(Debug)]
pub(crate) enum ProcessError {
    Timeout,
    Cancelled,
    Io(io::Error),
}

impl From<io::Error> for ProcessError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Runs `command` to completion, writing `stdin` to it and, if `capture` is set, reading both
/// output pipes; otherwise the output is discarded.
///
/// Kills the command, and on Unix every process in its process group, when `timeout` passes or
/// `cancel` completes first. The deadline also covers reading the pipes, which a descendant can
/// keep open after the command exits.
pub(crate) async fn output(
    command: &mut Command,
    stdin: Option<&[u8]>,
    capture: bool,
    timeout: Duration,
    cancel: impl Future<Output = ()>,
) -> Result<Output, ProcessError> {
    #[cfg(unix)]
    command.process_group(0);
    let output_pipe = || if capture { Stdio::piped() } else { Stdio::null() };
    let mut child = command
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(output_pipe())
        .stderr(output_pipe())
        .kill_on_drop(true)
        .spawn()?;
    let mut group = ProcessGroup(child.id());

    let stdin_pipe = child.stdin.take();
    let (stdout_pipe, stderr_pipe) = (child.stdout.take(), child.stderr.take());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let write = async move {
        if let (Some(mut pipe), Some(input)) = (stdin_pipe, stdin) {
            pipe.write_all(input).await?;
            pipe.shutdown().await?;
        }
        Ok(())
    };
    // Reap the child only after the pipes close, so its PID, which is also the group's ID, stays
    // reserved until the group is killed.
    let status = tokio::select! {
        status = async {
            tokio::try_join!(
                write,
                read_to_end(stdout_pipe, &mut stdout),
                read_to_end(stderr_pipe, &mut stderr),
            )?;
            let status = child.wait().await?;
            group.0 = None;
            io::Result::Ok(status)
        } => status?,
        _ = time::sleep(timeout) => {
            drop(group);
            child.kill().await?;
            return Err(ProcessError::Timeout);
        }
        _ = cancel => {
            drop(group);
            child.kill().await?;
            return Err(ProcessError::Cancelled);
        }
    };

    Ok(Output { status, stdout, stderr })
}

async fn read_to_end(pipe: Option<impl AsyncRead + Unpin>, buf: &mut Vec<u8>) -> io::Result<()> {
    if let Some(mut pipe) = pipe {
        pipe.read_to_end(buf).await?;
    }
    Ok(())
}

/// Kills the child's process group when dropped, so every way out of [`output`] that leaves the
/// child unreaped, including dropping its future, also stops the child's descendants.
#[cfg_attr(not(unix), allow(dead_code))]
struct ProcessGroup(Option<u32>);

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.0.and_then(|pid| libc::pid_t::try_from(pid).ok()) {
            // SAFETY: `kill` has no memory-safety preconditions. The child is not reaped yet, so
            // no other process can hold its ID as a group ID.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
}
