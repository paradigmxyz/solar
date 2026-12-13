"""Confined subprocesses and file reads for the NanoCodex drivers."""

import os
import shlex
import shutil
import signal
import stat
import subprocess
from pathlib import Path


def prefix():
    command = shlex.split(os.environ.get("NANOCODEX_SANDBOX", ""))
    if not command or not command[0]:
        raise ValueError("set NANOCODEX_SANDBOX to a confinement command")
    return command


def environment():
    # Cargo and rustup use the operator's installed toolchains and cached crates.
    # The confinement profile decides which filesystem paths are accessible.
    home = Path.home()
    return {
        **{
            key: os.environ[key]
            for key in ("PATH", "TMPDIR", "TMP", "TEMP", "SDKROOT", "DEVELOPER_DIR")
            if key in os.environ
        },
        "CARGO_HOME": os.environ.get("CARGO_HOME", str(home / ".cargo")),
        "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(home / ".rustup")),
        "CARGO_BUILD_JOBS": "1",
        "CARGO_INCREMENTAL": "0",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": os.devnull,
    }


def run(
    args,
    timeout,
    *,
    cwd=None,
    input=None,
    env=None,
    stdin=None,
    stdout=None,
    stderr=None,
    confined=True,
):
    with subprocess.Popen(
        [*prefix(), *args] if confined else args,
        cwd=cwd,
        env={**environment(), **(env or {})},
        stdin=subprocess.PIPE if input is not None else stdin or subprocess.DEVNULL,
        stdout=subprocess.PIPE if stdout is None else stdout,
        stderr=subprocess.PIPE if stderr is None else stderr,
        start_new_session=True,
    ) as process:
        try:
            out, err = process.communicate(input=input, timeout=timeout)
        finally:
            # Reap the job and its descendants even when a worker exits first.
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            except PermissionError:
                if process.poll() is None:
                    raise
            process.wait()
    return subprocess.CompletedProcess(args, process.returncode, out, err)


def open_regular(path):
    descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    if not stat.S_ISREG(os.fstat(descriptor).st_mode):
        os.close(descriptor)
        raise ValueError(f"{path.name} must be a regular file")
    return os.fdopen(descriptor, "rb")


def read_regular(path):
    with open_regular(path) as file:
        return file.read()


def snapshot_executable(source, destination):
    with open_regular(source) as binary, destination.open("xb") as snapshot:
        shutil.copyfileobj(binary, snapshot)
        os.fchmod(snapshot.fileno(), 0o500)
    return destination
