//! Deterministic reference, partition check, and supervised candidate worker.
//!
//! The candidate runs in a child process that never sees the input bytes. It
//! reads them one at a time through a probe service owned by this trusted
//! supervisor, which counts every request, rejects out-of-range indices, and
//! computes the verdict itself. A candidate that prints a forged answer or
//! exits early cannot change the supervisor's result.

use std::{
    env,
    ffi::OsString,
    io::{BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio},
};

fn reference(input: &[u8], needle: u8) -> usize {
    input.iter().position(|&byte| byte >= needle).unwrap_or(input.len())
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
    fn new(worker: &[OsString]) -> Self {
        let mut child = Command::new(&worker[0])
            .args(&worker[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn candidate worker");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self { child, stdin, stdout }
    }

    /// Run one case in the worker and return its answer and trusted read count.
    fn case(&mut self, input: &[u8], needle: u8) -> Option<(usize, usize)> {
        writeln!(self.stdin, "C {} {}", input.len(), needle).ok()?;
        self.stdin.flush().ok()?;
        let mut reads = 0usize;
        let mut answer = None;
        loop {
            let mut line = String::new();
            if (&mut self.stdout).take(64).read_line(&mut line).ok()? == 0 {
                break;
            }
            if !line.ends_with('\n') {
                return None;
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
            } else {
                return None;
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

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let Some(mode) = args.next() else { return ExitCode::FAILURE };
    let seed = args.next().and_then(|value| value.parse::<u64>().ok());
    let worker: Vec<_> = args.map(OsString::from).collect();
    if worker.is_empty() {
        return ExitCode::FAILURE;
    }
    match mode.as_str() {
        "replay" => {
            let input = [1, 4];
            let needle = 4;
            let expected = reference(&input, needle);
            let Some((actual, _)) = Supervisor::new(&worker).case(&input, needle) else {
                return ExitCode::FAILURE;
            };
            let ok = actual == expected && valid(&input, needle, actual);
            println!(
                r#"{{"input":[1,4],"needle":4,"reference":{expected},"candidate":{actual},"invariant":{ok}}}"#
            );
            if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        "check" => {
            let mut supervisor = Supervisor::new(&worker);
            let mut cases = 0;
            let mut ok = true;
            enumerate(&mut supervisor, &mut Vec::new(), 0, &mut cases, &mut ok);
            println!(r#"{{"cases":{cases},"reference_equal":{ok},"partition_valid":{ok}}}"#);
            if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        "measure" => {
            let Some(mut seed) = seed else {
                return ExitCode::FAILURE;
            };
            let initial_seed = seed;
            let mut supervisor = Supervisor::new(&worker);
            let mut actual = 0;
            let mut linear = 0;
            const LENGTH: usize = 4096;
            const INPUTS: usize = 4;
            for _ in 0..INPUTS {
                let mut input: Vec<_> = (0..LENGTH)
                    .map(|_| {
                        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                        (seed >> 32) as u8
                    })
                    .collect();
                input.sort_unstable();
                for needle in 0..=u8::MAX {
                    let Some((true, reads)) = check_case(&mut supervisor, &input, needle) else {
                        return ExitCode::FAILURE;
                    };
                    if needle != 0 && reads == 0 {
                        return ExitCode::FAILURE;
                    }
                    actual += reads;
                    linear += (reference(&input, needle) + 1).min(input.len());
                }
            }
            println!(
                r#"{{"seed":{initial_seed},"inputs":{INPUTS},"input_length":{LENGTH},"queries":{},"candidate_probes":{actual},"linear_reference_probes":{linear}}}"#,
                INPUTS * 256,
            );
            ExitCode::SUCCESS
        }
        _ => ExitCode::FAILURE,
    }
}
