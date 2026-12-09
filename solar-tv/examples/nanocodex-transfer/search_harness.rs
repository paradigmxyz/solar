//! Deterministic reference, partition check, and probe counter.

mod lower_bound;

use std::{env, process::ExitCode};

pub use input::Probe;

mod input {
    use std::sync::atomic::{AtomicUsize, Ordering};

    // The counter lives outside `Probe` so a candidate that replaces the probe
    // cannot reset the number of observed reads.
    static READS: AtomicUsize = AtomicUsize::new(0);

    pub fn reset() {
        READS.store(0, Ordering::SeqCst);
    }

    pub struct Probe<'a> {
        bytes: &'a [u8],
    }

    impl<'a> Probe<'a> {
        pub fn new(bytes: &'a [u8]) -> Self {
            Self { bytes }
        }

        pub fn len(&self) -> usize {
            self.bytes.len()
        }

        pub fn at(&mut self, index: usize) -> u8 {
            READS.fetch_add(1, Ordering::SeqCst);
            self.bytes[index]
        }

        pub fn reads(&self) -> usize {
            READS.load(Ordering::SeqCst)
        }
    }
}

fn reference(input: &[u8], needle: u8) -> usize {
    input.iter().position(|&byte| byte >= needle).unwrap_or(input.len())
}

fn valid(input: &[u8], needle: u8, result: usize) -> bool {
    result <= input.len()
        && input[..result].iter().all(|&byte| byte < needle)
        && input[result..].iter().all(|&byte| byte >= needle)
}

fn check(input: &[u8], needle: u8) -> usize {
    let expected = reference(input, needle);
    input::reset();
    let mut probe = Probe::new(input);
    let actual = lower_bound::lower_bound(&mut probe, needle);
    assert_eq!(actual, expected, "reference mismatch for {input:?} and {needle}");
    assert!(valid(input, needle, actual), "invalid partition");
    probe.reads()
}

fn enumerate(input: &mut Vec<u8>, first: usize, cases: &mut usize) {
    const VALUES: [u8; 6] = [0, 1, 7, 128, 254, 255];
    for needle in 0..=u8::MAX {
        check(input, needle);
        *cases += 1;
    }
    if input.len() == 6 {
        return;
    }
    for (index, &value) in VALUES.iter().enumerate().skip(first) {
        input.push(value);
        enumerate(input, index, cases);
        input.pop();
    }
}

fn main() -> ExitCode {
    match env::args().nth(1).as_deref() {
        Some("replay") => {
            let input = [1, 4];
            let needle = 4;
            let expected = reference(&input, needle);
            let actual = lower_bound::lower_bound(&mut Probe::new(&input), needle);
            println!(
                r#"{{"input":[1,4],"needle":4,"reference":{expected},"candidate":{actual},"invariant":{}}}"#,
                valid(&input, needle, actual)
            );
            return if expected == actual { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        Some("check") => {
            let mut cases = 0;
            enumerate(&mut Vec::new(), 0, &mut cases);
            println!(r#"{{"cases":{cases},"reference_equal":true,"partition_valid":true}}"#);
        }
        Some("measure") => {
            let input: Vec<_> = (0..4096).map(|index| (index / 16) as u8).collect();
            let mut actual = 0;
            let mut linear = 0;
            for needle in 0..=u8::MAX {
                actual += check(&input, needle);
                linear += reference(&input, needle) + 1;
            }
            println!(
                r#"{{"input_length":4096,"queries":256,"candidate_probes":{actual},"linear_reference_probes":{linear}}}"#
            );
        }
        _ => return ExitCode::FAILURE,
    }
    ExitCode::SUCCESS
}
