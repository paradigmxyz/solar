# Porting conventions

- Midnight is pinned in midnight.rev and never edited. Specs go in specs/<Area>.spec in
  apply_specs.py's format (crates/verify/uniswap-v2/apply_specs.py). run.sh concatenates every
  specs/*.spec, so @define names are global: prefix each with the file's area.
- Targets resolve in src/ only (--search src). A property that needs code Midnight does not have
  (a relational rule, a wrapper exposing an internal library function) goes in
  harness/<Name>.sol, copied to harness/ in the tree; import Midnight's files relatively
  ("../src/..."). Add each harness to targets.txt.
- One Certora spec file maps to one specs/<Area>.spec (and a harness if needed). Every Certora
  rule/invariant gets a PORT.md row: ported, changed form, weakened (how and why) or not ported
  (the concrete reason). Never drop a property silently.
- Gaps to close relative to Certora: loop_iter bounds with optimistic_loop and
  optimistic_hashing are unsound; solar-verify proves loops unboundedly, so state properties for
  any number of collaterals. Prove what Certora assumes (mulDiv axioms, summaries).
- A spec blocked by a solar-verify limitation: fix it in crates/verify/src with a test case
  under crates/verify/tests/cases, or record it in GAPS.md with a minimal repro.
- Run: cargo build -p solar-verify --release, then
  MIDNIGHT_OUT=target/mo-x crates/verify/midnight/run.sh FILE.sol -- --only C.fn --timeout 60000.
