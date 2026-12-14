//! Worker for the independently built search supervisor.

mod lower_bound;

use std::{
    io::{BufRead, Write},
    process::ExitCode,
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
            Self { len, marker: PhantomData }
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

fn main() -> ExitCode {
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
