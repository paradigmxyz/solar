//! Deterministic reference, partition check, and probe counter.

mod lower_bound;

use std::{env, process::ExitCode};

pub use input::Probe;

mod input {
    pub struct Probe<'a> {
        bytes: &'a [u8],
        reads: usize,
    }

    impl<'a> Probe<'a> {
        pub fn new(bytes: &'a [u8]) -> Self {
            Self { bytes, reads: 0 }
        }

        pub fn len(&self) -> usize {
            self.bytes.len()
        }

        pub fn at(&mut self, index: usize) -> u8 {
            self.reads += 1;
            self.bytes[index]
        }

        pub fn reads(&self) -> usize {
            self.reads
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
