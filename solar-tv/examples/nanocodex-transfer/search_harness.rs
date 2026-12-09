//! Deterministic reference, partition check, and supervised candidate worker.
//!
//! The candidate runs in a child process that never sees the input bytes. It
//! reads them one at a time through a probe service owned by this trusted
//! supervisor, which counts every request, rejects out-of-range indices, and
//! computes the verdict itself. A candidate that prints a forged answer or
//! exits early cannot change the supervisor's result.

mod lower_bound;

use std::{
    env,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio},
};

pub use input::Probe;

mod input {
    use std::{
        io::{BufRead, Write},
        marker::PhantomData,
    };

    pub struct Probe<'a> {
        len: usize,
        marker: PhantomData<&'a [u8]>,
    }

    impl<'a> Probe<'a> {
        pub fn new(len: usize) -> Self {
            Self {
                len,
                marker: PhantomData,
            }
        }

        pub fn len(&self) -> usize {
            self.len
        }

        /// Ask the supervisor for one byte. The supervisor counts the request.
        pub fn at(&mut self, index: usize) -> u8 {
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            writeln!(out, "R {index}").unwrap();
            out.flush().unwrap();
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line).unwrap();
            line.trim().parse().unwrap()
        }
    }
}

fn reference(input: &[u8], needle: u8) -> usize {
    input
        .iter()
        .position(|&byte| byte >= needle)
        .unwrap_or(input.len())
}

fn valid(input: &[u8], needle: u8, result: usize) -> bool {
    result <= input.len()
        && input[..result].iter().all(|&byte| byte < needle)
        && input[result..].iter().all(|&byte| byte >= needle)
}

struct Supervisor {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Supervisor {
    fn new() -> Self {
        let mut child = Command::new(env::current_exe().unwrap())
            .arg("--worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn candidate worker");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
        }
    }

    /// Run one case in the worker and return its answer and trusted read count.
    fn case(&mut self, input: &[u8], needle: u8) -> Option<(usize, usize)> {
        writeln!(self.stdin, "C {} {}", input.len(), needle).ok()?;
        self.stdin.flush().ok()?;
        let mut reads = 0usize;
        let mut answer = None;
        loop {
            let mut line = String::new();
            if self.stdout.read_line(&mut line).ok()? == 0 {
                break;
            }
            let line = line.trim();
            if let Some(index) = line.strip_prefix("R ") {
                let index: usize = index.parse().ok()?;
                if index >= input.len() {
                    return None;
                }
                reads += 1;
                writeln!(self.stdin, "{}", input[index]).ok()?;
                self.stdin.flush().ok()?;
            } else if let Some(value) = line.strip_prefix("A ") {
                answer = value.parse().ok();
                break;
            }
        }
        Some((answer?, reads))
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn check_case(supervisor: &mut Supervisor, input: &[u8], needle: u8) -> Option<(bool, usize)> {
    let expected = reference(input, needle);
    let (actual, reads) = supervisor.case(input, needle)?;
    Some((actual == expected && valid(input, needle, actual), reads))
}

fn enumerate(
    supervisor: &mut Supervisor,
    input: &mut Vec<u8>,
    first: usize,
    cases: &mut usize,
    ok: &mut bool,
) {
    const VALUES: [u8; 6] = [0, 1, 7, 128, 254, 255];
    for needle in 0..=u8::MAX {
        match check_case(supervisor, input, needle) {
            Some((true, _)) => {}
            _ => *ok = false,
        }
        *cases += 1;
    }
    if input.len() == 6 {
        return;
    }
    for (index, &value) in VALUES.iter().enumerate().skip(first) {
        input.push(value);
        enumerate(supervisor, input, index, cases, ok);
        input.pop();
    }
}

fn worker() -> ExitCode {
    let stdin = std::io::stdin();
    loop {
        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap() == 0 {
            return ExitCode::SUCCESS;
        }
        let line = line.trim();
        let Some(rest) = line.strip_prefix("C ") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let len: usize = parts.next().unwrap().parse().unwrap();
        let needle: u8 = parts.next().unwrap().parse().unwrap();
        let answer = lower_bound::lower_bound(&mut Probe::new(len), needle);
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        writeln!(out, "A {answer}").unwrap();
        out.flush().unwrap();
    }
}

fn main() -> ExitCode {
    match env::args().nth(1).as_deref() {
        Some("--worker") => worker(),
        Some("replay") => {
            let input = [1, 4];
            let needle = 4;
            let expected = reference(&input, needle);
            let Some((actual, _)) = Supervisor::new().case(&input, needle) else {
                return ExitCode::FAILURE;
            };
            let ok = actual == expected && valid(&input, needle, actual);
            println!(
                r#"{{"input":[1,4],"needle":4,"reference":{expected},"candidate":{actual},"invariant":{ok}}}"#
            );
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some("check") => {
            let mut supervisor = Supervisor::new();
            let mut cases = 0;
            let mut ok = true;
            enumerate(&mut supervisor, &mut Vec::new(), 0, &mut cases, &mut ok);
            println!(
                r#"{{"cases":{cases},"reference_equal":{ok},"partition_valid":{ok}}}"#
            );
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some("measure") => {
            let input: Vec<_> = (0..4096).map(|index| (index / 16) as u8).collect();
            let mut supervisor = Supervisor::new();
            let mut actual = 0;
            let mut linear = 0;
            let mut ok = true;
            for needle in 0..=u8::MAX {
                match check_case(&mut supervisor, &input, needle) {
                    Some((true, reads)) => actual += reads,
                    _ => ok = false,
                }
                linear += reference(&input, needle) + 1;
            }
            if !ok {
                return ExitCode::FAILURE;
            }
            println!(
                r#"{{"input_length":4096,"queries":256,"candidate_probes":{actual},"linear_reference_probes":{linear}}}"#
            );
            ExitCode::SUCCESS
        }
        _ => ExitCode::FAILURE,
    }
}
