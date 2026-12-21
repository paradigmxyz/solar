use crate::{
    lean::{Answer, Recorder, Role},
    sexp::{self, Sexp},
};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, channel},
    time::{Duration, Instant},
};

pub(crate) enum Res {
    Unsat,
    Sat(Vec<(String, String)>),
    Unknown(String),
}

/// A z3 process fed over a pipe. Z3 does not always honour its own :timeout (nonlinear integer
/// arithmetic in particular), so every answer is read against a wall-clock deadline: on overrun the
/// process is killed, a fresh one is started and the persistent part of the transcript (everything
/// sent outside check) is replayed, so later obligations still run.
///
/// A dry-run `Smt` has no process: it records the transcript and answers every query unknown.
pub(crate) struct Smt {
    z3: Option<Z3>,
    timeout_ms: u64,
    transcript: String,
    pub log: Option<String>,
    pub stats: Stats,
    /// the first error the solver reported for a command (cleared per function)
    error: Option<String>,
    /// What the solver was sent and asked, for `--emit-lean`.
    record: Option<Box<Recorder>>,
    /// What the next query is for, for `--emit-lean`; a query without one is a side query.
    pub role: Option<Role>,
    /// Ask z3 alone, with no race on unknown (`check_quick`).
    no_race: bool,
    /// Switch on the quantified facts (`|qon|`) in every query but grounded ones.
    pub qon: bool,
    ground: bool,
    /// The next query's goal has nonlinear arithmetic: if z3 has not answered within
    /// [`EARLY_RACE_MS`], the race starts beside it rather than after its short budget.
    pub early_race: bool,
    /// A race started beside the incremental query (`early_race`).
    pending: Option<Race>,
    /// The race of an open query (`Pending`) while the main z3 works on the same obligation
    /// another way (its grounded try): z3's checks stop once that race has proved it.
    watch: Option<Race>,
}

/// How long the incremental z3 runs alone on a nonlinear goal before the race joins it.
const EARLY_RACE_MS: u64 = 1000;

/// How often the incremental z3's wait looks at the race beside it.
const RACE_POLL: Duration = Duration::from_millis(100);

/// A query whose incremental z3 answer was unknown, with the race that continues it
/// (`Smt::check_begin`).
pub(crate) struct Pending {
    why: String,
    race: Option<Race>,
    role: Role,
    t0: Instant,
    guard: String,
    goal: String,
}

#[derive(Debug)]
enum RaceOutcome {
    Unsat,
    Sat(Vec<(String, String)>),
    Unknown,
}

/// Solvers racing on one query, each a process of its own (see [`Smt::race_start`]).
struct Race {
    rx: Receiver<(String, RaceOutcome)>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    hs: Vec<std::thread::JoinHandle<()>>,
    exact: bool,
    t0: Instant,
    /// Answers already taken from `rx` by `proved`, in arrival order.
    got: Vec<(String, RaceOutcome)>,
}

impl Race {
    /// Whether a racer has settled the query by now (proved unsat or found a validated
    /// counterexample), without waiting.
    fn proved(&mut self) -> bool {
        while let Ok(a) = self.rx.try_recv() {
            self.got.push(a);
        }
        self.got.iter().any(|(who, r)| {
            matches!(r, RaceOutcome::Unsat) || (who == "refute" && matches!(r, RaceOutcome::Sat(_)))
        })
    }
}

#[derive(Default, Clone, Debug)]
pub(crate) struct Stats {
    pub queries: usize,
    pub kills: usize,
    pub solver_ms: u128,
    pub cvc5_queries: usize,
    pub wins: std::collections::BTreeMap<String, usize>,
}

struct Z3 {
    child: Child,
    inp: ChildStdin,
    out: Receiver<String>,
    /// The output lines read so far that do not yet make a whole response.
    responses: sexp::Reader,
}

fn spawn(timeout_ms: u64) -> std::io::Result<Z3> {
    let mut child = Command::new(std::env::var("SOLAR_VERIFY_Z3").unwrap_or_else(|_| "z3".into()))
        .args(["-in", "-smt2"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut inp = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(l) => {
                    if tx.send(l).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    let _ = inp.write_all(
        format!("(set-option :produce-models true)\n(set-option :timeout {timeout_ms})\n(set-option :smt.mbqi true)\n").as_bytes(),
    );
    Ok(Z3 { child, inp, out: rx, responses: sexp::Reader::new() })
}

impl Drop for Smt {
    fn drop(&mut self) {
        if let Some(r) = self.record.take() {
            crate::lean::finish(r);
        }
        if let Some(z3) = &mut self.z3 {
            let _ = z3.child.kill();
            let _ = z3.child.wait();
        }
    }
}

impl Smt {
    pub(crate) fn new(timeout_ms: u64, log: bool) -> std::io::Result<Self> {
        let mut smt = Self::dry(log);
        smt.z3 = Some(spawn(timeout_ms)?);
        smt.timeout_ms = timeout_ms;
        Ok(smt)
    }

    /// An `Smt` that runs no solver (`--dry-run`).
    pub(crate) fn dry(log: bool) -> Self {
        Self {
            z3: None,
            timeout_ms: 0,
            transcript: String::new(),
            log: if log { Some(String::new()) } else { None },
            stats: Stats::default(),
            error: None,
            record: crate::lean::recorder(),
            role: None,
            no_race: false,
            qon: false,
            ground: false,
            early_race: false,
            pending: None,
            watch: None,
        }
    }

    fn raw(&mut self, s: &str) {
        if let Some(l) = &mut self.log {
            l.push_str(s);
        }
        if let Some(z3) = &mut self.z3 {
            let _ = z3.inp.write_all(s.as_bytes());
        }
    }

    /// Persistent commands (declarations, assertions, push/pop of a function scope).
    pub(crate) fn send(&mut self, s: &str) {
        if let Some(r) = &mut self.record {
            r.send(s);
        }
        self.transcript.push_str(s);
        self.raw(s);
    }

    fn restart(&mut self) {
        self.stats.kills += 1;
        let Some(z3) = &mut self.z3 else { return };
        let _ = z3.child.kill();
        let _ = z3.child.wait();
        if let Ok(mut fresh) = spawn(self.timeout_ms) {
            let _ = fresh.inp.write_all(self.transcript.as_bytes());
            *z3 = fresh;
        }
    }

    /// Cancels the incremental z3's running check (z3 answers it unknown and reads on).
    #[cfg(unix)]
    fn interrupt(&mut self) -> bool {
        let Some(z3) = &self.z3 else { return false };
        let Ok(pid) = i32::try_from(z3.child.id()) else { return false };
        // SAFETY: kill(2) on the pid of a child process this Smt owns and has not reaped.
        unsafe { libc::kill(pid, libc::SIGINT) == 0 }
    }

    #[cfg(not(unix))]
    fn interrupt(&mut self) -> bool {
        false
    }

    fn flush(&mut self) {
        if let Some(z3) = &mut self.z3 {
            let _ = z3.inp.flush();
        }
    }

    /// The solver's next response, or `None` past `deadline`.
    fn response(&mut self, deadline: Instant) -> Option<Sexp> {
        let z3 = self.z3.as_mut()?;
        loop {
            match z3.responses.read() {
                Some(Ok(response)) => return Some(response),
                // An unmatched `)`: the reader drops it and goes on.
                Some(Err(_)) => continue,
                None => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match z3.out.recv_timeout(left) {
                Ok(line) => {
                    z3.responses.push(&line);
                    z3.responses.push("\n");
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// The answer to a `check-sat`: `sat`, `unsat` or `unknown`.
    fn read_answer(&mut self, deadline: Instant) -> Option<String> {
        loop {
            let response = self.response(deadline)?;
            if let Some(answer @ ("sat" | "unsat" | "unknown")) = response.as_atom() {
                return Some(answer.to_string());
            }
            if response.head() == Some("error") {
                eprintln!("internal: z3 {response}");
                // a rejected command means the query is not the one we meant: no answer counts
                if self.error.is_none() {
                    self.error = Some(response.to_string());
                }
            }
        }
    }

    /// `read_answer`, but once a race on the same obligation (the one beside this query, or the
    /// watched one) has proved it, z3's check is interrupted (SIGINT cancels it and z3 answers
    /// unknown) rather than left to run out its budget; the race's answer is taken later.
    fn read_answer_watching(&mut self, deadline: Instant) -> Option<String> {
        if self.pending.is_none() && self.watch.is_none() {
            return self.read_answer(deadline);
        }
        loop {
            let first = self.read_answer((Instant::now() + RACE_POLL).min(deadline));
            if first.is_some() || Instant::now() >= deadline {
                return first;
            }
            if self.race_won() {
                if self.interrupt() {
                    return self.read_answer(Instant::now() + Duration::from_secs(5));
                }
                return self.read_answer(deadline);
            }
        }
    }

    /// Whether the race beside the current query, or the watched one, has proved it.
    fn race_won(&mut self) -> bool {
        self.pending.as_mut().is_some_and(Race::proved)
            || self.watch.as_mut().is_some_and(Race::proved)
    }

    /// Lends the race of an open query to the main z3's other tries at the same obligation
    /// (`read_answer_watching`), until `unwatch`.
    pub(crate) fn watch(&mut self, p: &mut Pending) {
        self.watch = p.race.take();
    }

    /// Gives the watched race back to its query.
    pub(crate) fn unwatch(&mut self, p: &mut Pending) {
        if let Some(r) = self.watch.take() {
            p.race = Some(r);
        }
    }

    /// Whether the watched race has proved its query.
    pub(crate) fn watch_proved(&mut self) -> bool {
        self.watch.as_mut().is_some_and(Race::proved)
    }

    /// Is goal valid under guard (and everything asserted so far)?
    pub(crate) fn timeout_ms(&self) -> u64 {
        self.timeout_ms
    }

    pub(crate) fn check_with_timeout(&mut self, guard: &str, goal: &str, ms: u64) -> Res {
        if self.z3.is_none() {
            return self.check(guard, goal, &[]);
        }
        let old = self.timeout_ms;
        self.timeout_ms = ms;
        self.raw(&format!("(set-option :timeout {ms})\n"));
        let r = self.check(guard, goal, &[]);
        self.timeout_ms = old;
        self.raw(&format!("(set-option :timeout {old})\n"));
        r
    }

    /// Is goal valid under guard, asked of z3 alone within `ms`: for side queries whose unknown
    /// costs nothing (inference candidates, the vacuity check), so no other solver races it.
    pub(crate) fn check_quick(&mut self, guard: &str, goal: &str, ms: u64) -> Res {
        self.no_race = true;
        let r = self.check_with_timeout(guard, goal, ms);
        self.no_race = false;
        r
    }

    /// `check_quick` without model-based quantifier instantiation: z3 answers unknown as soon as
    /// E-matching saturates instead of searching for a model until `ms` runs out. For side
    /// queries whose unknown and sat lead to the same choice (an inference candidate is dropped
    /// either way): under quantified invariants a false candidate otherwise costs the whole budget.
    pub(crate) fn check_side(&mut self, guard: &str, goal: &str, ms: u64) -> Res {
        if std::env::var("SOLAR_VERIFY_SIDE_MBQI").as_deref() == Ok("on") {
            return self.check_quick(guard, goal, ms);
        }
        self.raw("(set-option :smt.mbqi false)\n");
        let r = self.check_quick(guard, goal, ms);
        self.raw("(set-option :smt.mbqi true)\n");
        r
    }

    /// A grounded query (quantified facts switched off, their instances in `guard`): z3 alone,
    /// without MBQI, within `ms`.
    pub(crate) fn check_ground(&mut self, guard: &str, goal: &str, ms: u64) -> Res {
        self.ground = true;
        let r = self.check_side(guard, goal, ms);
        self.ground = false;
        r
    }

    /// Asks a grounded refinement query (z3 alone within `ms`, with or without MBQI) and, on sat,
    /// leaves its scope open so the model can be read with `model_eval` and `model_values` until
    /// `close_model`. Some(true) = unsat, Some(false) = sat (scope open), None = unknown.
    pub(crate) fn open_model(
        &mut self,
        guard: &str,
        goal: &str,
        ms: u64,
        mbqi: bool,
    ) -> Option<bool> {
        self.z3.as_ref()?;
        self.stats.queries += 1;
        let t0 = Instant::now();
        if !mbqi {
            self.raw("(set-option :smt.mbqi false)\n");
        }
        self.raw(&format!("(set-option :timeout {ms})\n"));
        self.raw(&format!("(push 1)\n(assert {guard})\n(assert (not {goal}))\n(check-sat)\n"));
        self.flush();
        if mbqi && let Some(d) = std::env::var_os("SOLAR_VERIFY_REFINE_DUMP") {
            let q = format!("(assert {guard})\n(assert (not {goal}))\n(check-sat)\n");
            let _ =
                std::fs::write(d, format!("{}(set-option :timeout {ms})\n{q}", self.transcript));
        }
        let deadline = t0 + Duration::from_millis(ms + 2000);
        let ans = self.read_answer_watching(deadline);
        if std::env::var_os("SOLAR_VERIFY_PROFILE").is_some() {
            let g: String = goal.chars().take(80).collect();
            eprintln!(
                "profile: {} ms {} by z3 [refine{}] {g}",
                t0.elapsed().as_millis(),
                ans.as_deref().unwrap_or("timeout"),
                if mbqi { ",mbqi" } else { "" }
            );
        }
        let r = match ans.as_deref() {
            None => {
                self.restart();
                self.stats.solver_ms += t0.elapsed().as_millis();
                return None;
            }
            Some("unsat") => Some(true),
            Some("sat") if self.error.is_none() => Some(false),
            _ => None,
        };
        self.stats.solver_ms += t0.elapsed().as_millis();
        if r != Some(false) {
            self.close_model();
        }
        r
    }

    /// The model's value of `t` (model completion on) in the scope `open_model` left open.
    pub(crate) fn model_eval(&mut self, t: &str) -> Option<Sexp> {
        self.raw(&format!("(eval {t} :completion true)\n"));
        self.flush();
        let r = self.response(Instant::now() + Duration::from_secs(5))?;
        if r.head() == Some("error") { None } else { Some(r) }
    }

    /// The model's values of `ts`, in the scope `open_model` left open.
    pub(crate) fn model_values(&mut self, ts: &[String]) -> Option<Vec<String>> {
        if ts.is_empty() {
            return Some(vec![]);
        }
        self.raw(&format!("(get-value ({}))\n", ts.join(" ")));
        self.flush();
        let r = self.response(Instant::now() + Duration::from_secs(5))?;
        if r.head() == Some("error") {
            return None;
        }
        let pairs = r.as_list()?;
        if pairs.len() != ts.len() {
            return None;
        }
        pairs.iter().map(|p| Some(p.as_list()?.get(1)?.to_string())).collect()
    }

    /// The counterexample values of `cex` (pretty-printed), in the scope `open_model` left open.
    pub(crate) fn model_cex(&mut self, cex: &[(String, String)]) -> Vec<(String, String)> {
        let mut out = vec![];
        for (name, term) in cex {
            match self.model_values(std::slice::from_ref(term)) {
                Some(v) => out.push((name.clone(), pretty(&v[0]))),
                None => break,
            }
        }
        out
    }

    /// Closes the scope `open_model` opened, restoring the timeout and MBQI.
    pub(crate) fn close_model(&mut self) {
        self.raw("(pop 1)\n");
        self.raw(&format!(
            "(set-option :timeout {})\n(set-option :smt.mbqi true)\n",
            self.timeout_ms
        ));
        self.flush();
    }

    /// The length of the persistent transcript, to slice it later with `transcript_from`.
    pub(crate) fn transcript_len(&self) -> usize {
        self.transcript.len()
    }

    /// The persistent commands sent since `transcript_len` was `at`.
    pub(crate) fn transcript_from(&self, at: usize) -> &str {
        self.transcript.get(at..).unwrap_or("")
    }

    /// Forget solver errors seen so far (once a function's scope is popped).
    pub(crate) fn clear_error(&mut self) {
        self.error = None;
    }

    /// Waits until the solver has run every command sent so far, and returns the first error it
    /// reported for one: a rejected command leaves the solver's assertions other than the ones
    /// meant, even when no query follows it, so nothing proved under them counts.
    pub(crate) fn sync_error(&mut self) -> Option<String> {
        if self.z3.is_some() {
            self.raw("(echo \"sv-sync\")\n");
            self.flush();
            let deadline = Instant::now() + Duration::from_millis(self.timeout_ms + 30_000);
            loop {
                let Some(response) = self.response(deadline) else {
                    self.error.get_or_insert_with(|| "the solver did not answer".into());
                    break;
                };
                if matches!(response.as_atom(), Some("sv-sync" | "\"sv-sync\"")) {
                    break;
                }
                if response.head() == Some("error") {
                    eprintln!("internal: z3 {response}");
                    self.error.get_or_insert_with(|| response.to_string());
                }
            }
        }
        self.error.clone()
    }

    pub(crate) fn check(&mut self, guard: &str, goal: &str, cex: &[(String, String)]) -> Res {
        match self.check_begin(guard, goal, cex) {
            Ok(r) => r,
            Err(p) => self.check_end(p),
        }
    }

    /// The first part of `check`: the incremental z3 query. Its answer when it settles the query
    /// (or no race follows), else the query with its race running, for `check_end` (or
    /// `check_abort`); the main z3 is free meanwhile.
    pub(crate) fn check_begin(
        &mut self,
        guard: &str,
        goal: &str,
        cex: &[(String, String)],
    ) -> Result<Res, Box<Pending>> {
        let guard = if self.qon && !self.ground {
            format!("(and |qon| {guard})")
        } else {
            guard.to_string()
        };
        let role = self.role.take().unwrap_or(Role::Side);
        let t0 = Instant::now();
        match self.check_inner(&guard, goal, cex) {
            Ok((res, solver)) => Ok(self.finish(&guard, goal, role, t0, res, solver)),
            Err((why, race)) => {
                Err(Box::new(Pending { why, race, role, t0, guard, goal: goal.to_string() }))
            }
        }
    }

    /// The race of a query `check_begin` left open, and its answer.
    pub(crate) fn check_end(&mut self, p: Box<Pending>) -> Res {
        let Pending { why, race, role, t0, guard, goal } = *p;
        let (res, solver) = match race.and_then(|r| self.race_finish(r)) {
            Some((RaceOutcome::Unsat, who)) => {
                *self.stats.wins.entry(who.clone()).or_default() += 1;
                (Res::Unsat, Some(who))
            }
            // Validated exact integer model from `refute`, or the same Int query from `z3(int)`.
            Some((RaceOutcome::Sat(vals), who)) if who == "refute" || who == "z3(int)" => {
                *self.stats.wins.entry(who.clone()).or_default() += 1;
                (Res::Sat(vals), Some(who))
            }
            Some((RaceOutcome::Sat(_), who)) => {
                (Res::Unknown(format!("{why}; {who} found a model of the query")), None)
            }
            _ => (Res::Unknown(why), None),
        };
        self.finish(&guard, &goal, role, t0, res, solver)
    }

    /// Whether the race of a query `check_begin` left open has proved it already.
    pub(crate) fn race_proved(&mut self, p: &mut Pending) -> bool {
        p.race.as_mut().is_some_and(Race::proved)
    }

    /// Stops the race of a query `check_begin` left open, whose answer is no longer needed.
    pub(crate) fn check_abort(&mut self, p: Box<Pending>) {
        if let Some(r) = p.race {
            self.race_stop(r);
        }
    }

    /// Profiles and records a query's answer.
    fn finish(
        &mut self,
        guard: &str,
        goal: &str,
        role: Role,
        t0: Instant,
        res: Res,
        solver: Option<String>,
    ) -> Res {
        // SOLAR_VERIFY_PROFILE: one line per query, its role, answer and time.
        if std::env::var_os("SOLAR_VERIFY_PROFILE").is_some() {
            let what = match &role {
                Role::Obligation { kind, .. } => kind.as_str(),
                Role::Split { .. } => "split",
                Role::Side => "side",
                Role::Advisory => "advisory",
            };
            let answer = match &res {
                Res::Unsat => "unsat",
                Res::Sat(_) => "sat",
                Res::Unknown(_) => "unknown",
            };
            let goal: String = goal.chars().take(80).collect();
            eprintln!(
                "profile: {} ms {answer} by {} [{what}] {goal}",
                t0.elapsed().as_millis(),
                solver.as_deref().unwrap_or("-")
            );
        }
        if let Some(r) = &mut self.record {
            let answer = match &res {
                Res::Unsat => Answer::Unsat,
                Res::Sat(_) => Answer::Sat,
                Res::Unknown(_) if self.z3.is_none() => Answer::NotRun,
                Res::Unknown(why) => Answer::Unknown(why.clone()),
            };
            r.query(guard, goal, role, answer, solver);
        }
        res
    }

    /// Records a query the encoder settled without a solver (see [`Answer::Settled`]).
    pub(crate) fn settled(&mut self, guard: &str, goal: &str, role: Role, why: &'static str) {
        if let Some(r) = &mut self.record {
            r.query(guard, goal, role, Answer::Settled(why), None);
        }
    }

    /// Whether the queries are recorded for `--emit-lean`, which wants one query per obligation.
    pub(crate) fn recording(&self) -> bool {
        self.record.is_some()
    }

    /// The index the next recorded query will have, for naming a case split's parent.
    pub(crate) fn next_query(&self) -> usize {
        self.record.as_ref().map_or(0, |r| r.len())
    }

    /// Marks recorded query `i` as proved by its case split.
    pub(crate) fn split(&mut self, i: usize) {
        if let Some(r) = &mut self.record {
            r.split(i);
        }
    }

    /// The incremental query, and its answer with the solver that gave it; or why z3 left it
    /// unknown, with the race it continues in.
    fn check_inner(
        &mut self,
        guard: &str,
        goal: &str,
        cex: &[(String, String)],
    ) -> Result<(Res, Option<String>), (String, Option<Race>)> {
        if self.z3.is_none() {
            self.stats.queries += 1;
            self.raw(&format!("(push 1)\n(assert {guard})\n(assert (not {goal}))\n(check-sat)\n"));
            self.raw("(pop 1)\n");
            return Ok((Res::Unknown("unknown (--dry-run)".into()), None));
        }
        // The incremental Int query gets an eighth of the budget (at least 2 s); what it leaves
        // undecided then races the bitvector lowering and a fresh Int query for the full budget,
        // so the race no longer waits out the whole timeout first.
        let full = self.timeout_ms;
        let short = if self.no_race { full } else { (full / 8).max(2000).min(full) };
        // A nonlinear goal does not wait for the short budget: the race joins z3 after
        // EARLY_RACE_MS (see `check_z3`), so it gets its full budget from nearly the start.
        let early = std::mem::take(&mut self.early_race) && short < full;
        let r = if short < full {
            self.timeout_ms = short;
            self.raw(&format!(
                "(set-option :timeout {short})
"
            ));
            let r = self.check_z3(guard, goal, cex, early.then_some(full));
            self.timeout_ms = full;
            self.raw(&format!(
                "(set-option :timeout {full})
"
            ));
            r
        } else {
            self.check_z3(guard, goal, cex, None)
        };
        let pending = self.pending.take();
        if let Some(e) = self.error.clone() {
            if let Some(p) = pending {
                self.race_stop(p);
            }
            return Ok((Res::Unknown(format!("internal solver error: {e}")), None));
        }
        let Res::Unknown(why) = r else {
            if let Some(p) = pending {
                self.race_stop(p);
            }
            return Ok((r, Some("z3".into())));
        };
        if self.no_race {
            return Ok((Res::Unknown(why), None));
        }
        let race = pending.or_else(|| self.race_start(guard, goal, cex, short < full, full));
        Err((why, race))
    }

    /// Like Foundry's symbolic engine: when z3 gives up, race other solvers and encodings on the
    /// same query and take the first definite answer. cvc5 gets the integer query; bitwuzla and z3
    /// get its exact bitvector lowering (bvlower), which settles the bit-twiddling and wide
    /// fixed-point arithmetic integer solvers struggle with.
    /// Starts the solvers on the query, each in a thread of its own, with `t` ms each.
    fn race_start(
        &self,
        guard: &str,
        goal: &str,
        cex: &[(String, String)],
        int_z3: bool,
        t: u64,
    ) -> Option<Race> {
        if std::env::var("SOLAR_VERIFY_RACE").as_deref() == Ok("off") {
            return None;
        }
        let q = format!("(assert {guard})\n(assert (not {goal}))\n(check-sat)\n");
        // The scripts keep their push commands: z3 then answers as the incremental solver does,
        // which settles invariant checks under many quantified invariants where its
        // preprocessing of the same commands without scopes does not (17 s against unknown at
        // 60 s on one such check).
        let transcript = &self.transcript;
        let int_script =
            format!("(set-logic ALL)\n{}{q}", cvc5_script(&transcript.replace("bv2int", "bv2nat")));
        let mut jobs: Vec<(String, String, Vec<String>, String)> = vec![];
        let cvc5 = std::env::var("SOLAR_VERIFY_CVC5").unwrap_or_else(|_| "cvc5".into());
        if cvc5 != "off" {
            jobs.push((
                "cvc5".into(),
                cvc5.clone(),
                vec![
                    "--lang=smt2".into(),
                    "--incremental".into(),
                    "--arrays-exp".into(),
                    format!("--tlimit={t}"),
                ],
                int_script,
            ));
        }
        if int_z3 {
            jobs.push((
                "z3(int)".into(),
                std::env::var("SOLAR_VERIFY_Z3").unwrap_or_else(|_| "z3".into()),
                vec!["-in".into(), "-smt2".into(), format!("-t:{t}")],
                format!("{transcript}{q}"),
            ));
        }
        // The integer query without the bitvector definitions earlier statements left behind
        // (twins `x = bv2nat(x#bv)`, masks such as a cleared bit): z3 bridges every such term
        // to integers, which stalls arithmetic goals that never needed them (rounding asserts
        // after a bitmap loop: 2 s without them, 7 s to over 60 s with).
        // Only definitions and facts are dropped, never a path guard, so this is a weakening:
        // its unsat proves the goal, its sat is ignored.
        if let Some(nobv) = without_bv_facts(transcript) {
            jobs.push((
                "z3(int,nobv)".into(),
                std::env::var("SOLAR_VERIFY_Z3").unwrap_or_else(|_| "z3".into()),
                vec!["-in".into(), "-smt2".into(), format!("-t:{t}")],
                format!("{nobv}{q}"),
            ));
        }
        let lowered = crate::bvlower::lower(&format!("{transcript}{q}"));
        if let Some((bv, dropped, w)) = &lowered {
            if std::env::var_os("SOLAR_VERIFY_DEBUG").is_some() {
                eprintln!("bvlower: width {w}, {dropped} assertions dropped, {} bytes", bv.len());
            }
            let quantified = bv.contains("(forall") || bv.contains("(exists");
            let bw = std::env::var("SOLAR_VERIFY_BITWUZLA").unwrap_or_else(|_| "bitwuzla".into());
            if bw != "off" && !quantified {
                jobs.push((
                    "bitwuzla(bv)".into(),
                    bw,
                    vec![format!("--time-limit={t}")],
                    bv.clone(),
                ));
            } else if bw != "off" {
                // bitwuzla takes no quantifiers: it gets the query without its quantified
                // assertions, a weakening whose unsat still proves the goal (the nonlinear
                // rounding steps need only the path's own arithmetic)
                let qf: String = bv
                    .split_inclusive('\n')
                    .filter(|l| {
                        !(l.starts_with("(assert")
                            && (l.contains("(forall") || l.contains("(exists")))
                    })
                    .collect();
                jobs.push(("bitwuzla(bv,qf)".into(), bw, vec![format!("--time-limit={t}")], qf));
            }
            jobs.push((
                "z3(bv)".into(),
                std::env::var("SOLAR_VERIFY_Z3").unwrap_or_else(|_| "z3".into()),
                vec!["-in".into(), "-smt2".into(), format!("-t:{t}")],
                bv.clone(),
            ));
            if quantified && cvc5 != "off" {
                jobs.push((
                    "cvc5(bv)".into(),
                    cvc5,
                    vec!["--lang=smt2".into(), "--arrays-exp".into(), format!("--tlimit={t}")],
                    format!("(set-logic ALL)\n{}", cvc5_script(bv)),
                ));
            }
        }
        let exact = matches!(&lowered, Some((_, 0, _)));
        let t0 = Instant::now();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = channel::<(String, RaceOutcome)>();
        let mut hs = vec![];
        if std::env::var("SOLAR_VERIFY_NRA_REFUTE").as_deref() != Ok("off") {
            let (tx, cancel) = (tx.clone(), cancel.clone());
            let transcript = transcript.clone();
            let guard = guard.to_string();
            let goal = goal.to_string();
            let cex = cex.to_vec();
            hs.push(std::thread::spawn(move || {
                let r = match crate::refute::refute(&transcript, &guard, &goal, &cex, t, &cancel) {
                    Some(vals) => RaceOutcome::Sat(vals),
                    None => RaceOutcome::Unknown,
                };
                let _ = tx.send(("refute".into(), r));
            }));
        }
        for (name, bin, args, script) in jobs {
            let (tx, cancel) = (tx.clone(), cancel.clone());
            hs.push(std::thread::spawn(move || {
                let r = match run_solver(&bin, &args, &script, t + 2000, &cancel) {
                    Some(true) => RaceOutcome::Unsat,
                    Some(false) => RaceOutcome::Sat(vec![]),
                    None => RaceOutcome::Unknown,
                };
                let _ = tx.send((name, r));
            }));
        }
        Some(Race { rx, cancel, hs, exact, t0, got: vec![] })
    }

    /// Waits for the first definite answer of a started race, then stops the rest.
    fn race_finish(&mut self, race: Race) -> Option<(RaceOutcome, String)> {
        let Race { rx, cancel, hs, exact, t0, got } = race;
        let waited = Instant::now();
        let mut answer = None;
        let mut got = got.into_iter();
        for _ in 0..hs.len() {
            // the answers `Race::proved` already took, then the rest as they come
            let next = if let Some(g) = got.next() { Ok(g) } else { rx.recv() };
            let Ok((name, r)) = next else { break };
            if std::env::var_os("SOLAR_VERIFY_DEBUG").is_some() {
                eprintln!("race: {name} -> {r:?} after {} ms", t0.elapsed().as_millis());
            }
            match r {
                RaceOutcome::Unsat => {
                    answer = Some((RaceOutcome::Unsat, name));
                    break;
                }
                // Validated exact model from `refute`, or exact-encoding sat (never weakened `,qf`
                // / `,nobv`).
                RaceOutcome::Sat(vals)
                    if answer.is_none()
                        && (name == "refute"
                            || name == "cvc5"
                            || name == "z3(int)"
                            || (exact && !name.ends_with(",qf)") && !name.ends_with(",nobv)"))) =>
                {
                    answer = Some((RaceOutcome::Sat(vals), name));
                    break;
                }
                _ => {}
            }
        }
        cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        for h in hs {
            let _ = h.join();
        }
        self.stats.cvc5_queries += 1;
        self.stats.solver_ms += waited.elapsed().as_millis();
        answer
    }

    /// Stops a race whose answer is no longer needed.
    fn race_stop(&mut self, race: Race) {
        race.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        for h in race.hs {
            let _ = h.join();
        }
        self.stats.cvc5_queries += 1;
    }

    /// Asks the query of the incremental z3. With `early` (the race's budget), a race starts
    /// beside it once EARLY_RACE_MS pass without an answer, left in `pending` for `check_inner`.
    fn check_z3(
        &mut self,
        guard: &str,
        goal: &str,
        cex: &[(String, String)],
        early: Option<u64>,
    ) -> Res {
        self.stats.queries += 1;
        let t0 = Instant::now();
        let deadline = t0 + Duration::from_millis(self.timeout_ms + 2000);
        self.raw(&format!("(push 1)\n(assert {guard})\n(assert (not {goal}))\n(check-sat)\n"));
        self.flush();
        let mut first = None;
        if let Some(budget) = early {
            first = self.read_answer((t0 + Duration::from_millis(EARLY_RACE_MS)).min(deadline));
            if first.is_none() {
                self.pending = self.race_start(guard, goal, cex, true, budget);
            }
        }
        let Some(ans) = first.or_else(|| self.read_answer_watching(deadline)) else {
            self.restart();
            self.stats.solver_ms += t0.elapsed().as_millis();
            return Res::Unknown(format!("timeout after {} ms (solver killed)", self.timeout_ms));
        };
        let res = match ans.as_str() {
            "unsat" => Res::Unsat,
            "sat" => {
                let mut vals = vec![];
                let deadline = Instant::now() + Duration::from_secs(5);
                for (name, term) in cex {
                    self.raw(&format!("(get-value ({term}))\n"));
                    self.flush();
                    let Some(response) = self.response(deadline) else {
                        break;
                    };
                    // `((term value))`
                    let value = match response.as_list() {
                        Some([pair]) => match pair.as_list() {
                            Some([_, value]) => value.to_string(),
                            _ => pair.to_string(),
                        },
                        _ => response.to_string(),
                    };
                    vals.push((name.clone(), pretty(&value)));
                }
                Res::Sat(vals)
            }
            other => {
                self.raw("(get-info :reason-unknown)\n");
                self.flush();
                let why = self
                    .response(Instant::now() + Duration::from_secs(2))
                    .map(|why| why.to_string())
                    .unwrap_or_default();
                Res::Unknown(format!("{other} {why}"))
            }
        };
        self.raw("(pop 1)\n");
        self.stats.solver_ms += t0.elapsed().as_millis();
        res
    }
}

fn pretty(v: &str) -> String {
    let v = v.trim();
    if let Some(n) = v.strip_prefix("(- ").and_then(|x| x.strip_suffix(')')) {
        return format!("-{n}");
    }
    if v.len() > 120 { format!("{}…", &v[..120]) } else { v.to_string() }
}

/// `script` without its asserted facts that mention bitvectors, other than path-guard
/// definitions (`(assert (= |g@n| ...))`, which tie a path's conditions together): the
/// weakened script of the race's `z3(int,nobv)`. None when nothing would be dropped.
fn without_bv_facts(script: &str) -> Option<String> {
    let bv = |l: &str| {
        l.contains("bv2nat") || l.contains("int2bv") || l.contains("(_ bv") || l.contains("#bv")
    };
    let balanced = |l: &str| {
        let mut depth = 0i64;
        let mut quoted = false;
        for c in l.chars() {
            match c {
                '|' => quoted = !quoted,
                '(' if !quoted => depth += 1,
                ')' if !quoted => depth -= 1,
                _ => {}
            }
        }
        depth == 0 && !quoted
    };
    let mut out = String::with_capacity(script.len());
    let mut dropped = false;
    for l in script.split_inclusive('\n') {
        if l.starts_with("(assert ") && !l.starts_with("(assert (= |g@") && bv(l) && balanced(l) {
            dropped = true;
            continue;
        }
        out.push_str(l);
    }
    dropped.then_some(out)
}

/// `script` as cvc5 accepts it: symbols starting with `@` or `.` are reserved there, even
/// quoted, and a constant array must hold a value (z3 takes any term), so
/// `((as const (Array I E)) t)` of a non-value `t` (a struct's zero constant) becomes a fresh
/// array constant equal to `t` at every index, declared before the line that first uses it.
fn cvc5_script(script: &str) -> String {
    const HEAD: &str = "((as const (Array ";
    let script = script.replace("|@", "|at@").replace("|.", "|dot.");
    if !script.contains(HEAD) {
        return script;
    }
    let mut names: Vec<(String, String)> = vec![];
    let mut out = String::with_capacity(script.len());
    for line in script.split_inclusive('\n') {
        let mut rest = line;
        let mut new = String::new();
        let mut decls = String::new();
        while let Some(at) = rest.find(HEAD) {
            new.push_str(&rest[..at]);
            let tail = &rest[at..];
            // the balanced term starting at `at`
            let mut depth = 0i32;
            let mut end = None;
            for (k, c) in tail.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(k + 1);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let Some(end) = end else {
                new.push_str(tail);
                rest = "";
                break;
            };
            let term = &tail[..end];
            rest = &tail[end..];
            let parsed = sexp::parse(term).next().and_then(Result::ok);
            let parts = parsed.as_ref().and_then(|p| {
                let items = p.as_list()?;
                let [head, arg] = items else { return None };
                let sort = head.as_list()?.get(2)?;
                let idx = sort.as_list()?.get(1)?.to_string();
                Some((sort.to_string(), idx, arg.clone()))
            });
            match parts {
                Some((sort, idx, arg))
                    if arg.as_atom().is_some_and(|a| {
                        !(a == "true" || a == "false" || a.bytes().all(|b| b.is_ascii_digit()))
                    }) =>
                {
                    let key = term.to_string();
                    let name = match names.iter().find(|(k, _)| *k == key) {
                        Some((_, n)) => n.clone(),
                        None => {
                            let n = format!("|cvc5.const@{}|", names.len());
                            decls.push_str(&format!(
                                "(declare-const {n} {sort})\n(assert (forall ((|cvc5.i| {idx})) (= (select {n} |cvc5.i|) {arg})))\n"
                            ));
                            names.push((key, n.clone()));
                            n
                        }
                    };
                    new.push_str(&name);
                }
                _ => new.push_str(term),
            }
        }
        new.push_str(rest);
        out.push_str(&decls);
        out.push_str(&new);
    }
    out
}

/// Run one solver on a script; Some(true) = unsat, Some(false) = sat, None = unknown/timeout/error.
fn run_solver(
    bin: &str,
    args: &[String],
    script: &str,
    timeout_ms: u64,
    cancel: &std::sync::atomic::AtomicBool,
) -> Option<bool> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut inp = child.stdin.take()?;
    let script = script.to_string();
    let w = std::thread::spawn(move || {
        let _ = inp.write_all(script.as_bytes());
    });
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut s);
        s
    });
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if cancel.load(std::sync::atomic::Ordering::SeqCst) || Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => break,
        }
    }
    let _ = w.join();
    let text = reader.join().unwrap_or_default();
    if std::env::var_os("SOLAR_VERIFY_DEBUG").is_some()
        && let Some(e) = text.lines().find(|l| l.contains("error"))
    {
        eprintln!("{bin}: {e}");
    }
    let last = text
        .lines()
        .rev()
        .find(|l| matches!(l.trim(), "sat" | "unsat" | "unknown"))?
        .trim()
        .to_string();
    match last.as_str() {
        "unsat" => Some(true),
        "sat" => Some(false),
        _ => None,
    }
}

/// Runs a closed script on a fresh z3 within `timeout_ms` and returns its responses.
pub(crate) fn run_script(script: &str, timeout_ms: u64) -> Option<Vec<Sexp>> {
    let bin = std::env::var("SOLAR_VERIFY_Z3").unwrap_or_else(|_| "z3".into());
    let mut child = Command::new(bin)
        .args(["-in", "-smt2"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut inp = child.stdin.take()?;
    let script = script.to_string();
    let w = std::thread::spawn(move || {
        let _ = inp.write_all(script.as_bytes());
    });
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut s);
        s
    });
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => return None,
        }
    }
    let _ = w.join();
    let text = reader.join().ok()?;
    Some(sexp::parse(&text).filter_map(Result::ok).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command the solver rejects is reported, even with no query after it.
    #[test]
    fn sync_reports_rejected_command() {
        let Ok(mut smt) = Smt::new(1000, false) else {
            assert!(std::env::var_os("SOLAR_VERIFY_REQUIRE_Z3").is_none(), "z3 not found");
            return;
        };
        assert_eq!(smt.sync_error(), None);
        smt.send("(declare-const x Int)\n(declare-const a (Array Int Int))\n(assert (= (to_real a) 1.0))\n");
        assert!(smt.sync_error().is_some_and(|e| e.contains("error")));
        smt.clear_error();
        smt.send("(assert (= x 1))\n");
        assert_eq!(smt.sync_error(), None);
    }

    #[test]
    fn nobv_keeps_guards() {
        let s = "(declare-const |x#bv256| (_ BitVec 256))\n(assert (= |x| (bv2nat |x#bv256|)))\n(assert (= |g@3| (and |g@2| (= (bv2nat |x#bv256|) 1))))\n(assert (= |y| (+ |x| 1)))\n";
        assert_eq!(
            super::without_bv_facts(s).unwrap(),
            "(declare-const |x#bv256| (_ BitVec 256))\n(assert (= |g@3| (and |g@2| (= (bv2nat |x#bv256|) 1))))\n(assert (= |y| (+ |x| 1)))\n"
        );
        assert_eq!(super::without_bv_facts("(assert (= |y| 1))\n"), None);
    }

    #[test]
    fn cvc5_const_arrays() {
        let s = "(declare-const |z| S)\n(assert (= |@a| ((as const (Array Int S)) |z|)))\n(assert (= b ((as const (Array Int Int)) 0)))\n";
        assert_eq!(
            super::cvc5_script(s),
            "(declare-const |z| S)\n(declare-const |cvc5.const@0| (Array Int S))\n(assert (forall ((|cvc5.i| Int)) (= (select |cvc5.const@0| |cvc5.i|) |z|)))\n(assert (= |at@a| |cvc5.const@0|))\n(assert (= b ((as const (Array Int Int)) 0)))\n"
        );
    }
}
