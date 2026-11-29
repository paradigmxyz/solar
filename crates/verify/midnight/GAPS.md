# solar-verify gaps found by the Midnight port

## gaps (verifier fixes, branch verify-midnight-gaps)

No-spec Midnight run (`run.sh src/Midnight.sol -- --jobs 2 --timeout 60000`, 4-CPU box shared
with other agents, so wall times are noisy):

| solar-verify | modelled | wall | summed fn time | slowest functions |
|---|---|---|---|---|
| verify-midnight (before) | 38/45 (clz, array literals, aliased-memory check) | n/a | n/a | n/a |
| d00f8ddd+34efb932 (items 1-6 plus ground hash injectivity) | 44/45 (take: alias through touchMarket) | 497 s | 836 s | liquidate 427 s, withdrawCollateral 204 s, isHealthy 98 s |
| 9a944e4b (+ Houdini/vacuity bounds, early bv race, quiet create2, alias refinement) | 45/45 | 117 s | 230 s | liquidate 64 s, take 49 s, withdrawCollateral 45 s |

The lost attempt measured 33 min before the ground-injectivity change and 3 min after; the
first row above already has it.

Closed (each with a test under crates/verify/tests/cases):

- aliased-memory check counted value arguments, external calls, bodiless interface
  declarations and arguments merely passed on as writes (memalias_writes.sol).
- clz (EIP-7939) modelled exactly (clz.sol); inline array literals (arraylit.sol);
  contract-less recursion unfolded twice, a third call must be unreachable (recursion.sol).
- SOUNDNESS: uint16 * uint256 was computed at 16 bits (widen.sol).
- SOUNDNESS: a revealed opaque body was equated with its in-range application even out of
  range, making lemmas vacuous (reveal_range.sol; broadcast.sol's lemmas and the README example
  were vacuous at x = 2^256 - 1 and now carry the bound).
- spec `<<` by a symbolic amount is exact (shl_spec.sol).
- create2 of abi.encodePacked(SSTORE2_PREFIX, data) is no external call (create_quiet.sol).

Also closed since: struct dynamic-array lengths (struct_len.sol), pure-call linking
(pure_link.sol), keccak256 of constant strings (hash_const.sol), apply_specs features
(tests/apply_specs), frame ghosts (frame_ghost.sol), library specs naming host state
(host_state_spec.sol), new arrays own their memory (memalias_new.sol), view calls from inlined
libraries (view_from_lib.sol), recursive opaque reveal needs a proved measure (SOUNDNESS,
opaque_recursion.sol), function-level decreases (fn_decreases.sol), abs intervals in the bv
lowering, Houdini/vacuity bounds. Midnight.withdraw with every area's specs (SOLAR_VERIFY_PROFILE):
solver time 75 s -> 37 s, now dominated by Houdini side queries that z3 cannot settle under
quantified invariants (0.5 s each).

Open:

- Popcount relations do not close by bit-blasting the whole SWAR (z3 300 s on the lowered
  query); they close through the stage lemmas in harness/BitmapHarness.sol (PopLemmas).
- Closed by 6cb0f4a0: a spec application of a pure function with a succeeds-if and ensures
  carries its contract (requires and succeeds-if imply the ensures; ground per application,
  quantified under binders; not in the proofs its own proof rests on). pure_contract.sol.
- Closed by 6cb0f4a0 and a8823b60: @custom:call-stable R (see the liq section). call_stable.sol.
- Closed by 6cb0f4a0: unchecked int negation wraps only at the type's minimum, as an ite, so
  path facts bound it. neg_wrap.sol.
- Open: a bitmap-sum spec function with fixed-array parameters (liq blocker 2): not retested.

### gaps round 2 (verifier, branch verify-midnight-gaps)

Timings, merged tree, every area's specs, --timeout 60000, loaded 4-CPU box:

| Function | before round 2 | after (7a2a3254) |
|---|---|---|
| withdraw | unsupported in src/Midnight.sol; > 25 min, 16 unknown via AuthHarness | 7.5 min, 3-4 unknown (acct asserts, credit-zero invariant) |
| updatePosition | > 30 min (auth: 1017 s, 100/149 unknown at --timeout 10000) | 2.1 min, 1 unknown |
| AuthHarness.touchMarket (auth specs, --timeout 10000) | 885 s, 46/144 unknown (6cb0f4a0) | 14 s ✔ |
| multicall | no result in 67 min | 11-17 s ✔ |
| Houdini side query (unknown) | 0.5 s each | 30-300 ms |
| full src/Midnight.sol run | not finished (the earlier 90-min CollateralBitmap run did not end either) | 69.5 min: 41/45 ✔, take stopped at 69 min, liquidate 41.5 min |

Functions over 5 min (take, liquidate, withdraw) are dominated by obligations the solver cannot
settle, each costing the timeout plus up to two split timeouts.

- Closed by 611e4dbb: the merged tree reported Midnight.withdraw (and every function with
  AuthFrames' statement broadcasts) unsupported, because src/Midnight.sol named MulDivLemmas
  without importing it. A contract's @custom:spec-import PATH loads a file for specs only;
  Midnight spec-imports harness/MulDivLemmas.sol. This also gives spec-only libraries visible to
  every file (liq blocker 4). spec_import.sol.
- Closed by d9eed327: Houdini side queries run without MBQI (a false candidate is dropped when
  E-matching saturates instead of after its 0.5 s budget). houdini_quantified.sol.
- Closed by 6cb0f4a0: grounded queries. Quantified facts sit behind activation literals; every
  query is first asked with each quantified fact on its path replaced by its instances at the
  mapping keys the goal reaches (and fresh constants for the goal's own foralls), a sound
  quantifier-free weakening, then with the quantifiers. Lemma axioms keep their triggers.
  ground.sol.
- Closed by 4d935d3e: multicall's delegatecall loop filled the 400-candidate inference cap with
  pairwise relations and lost every contract invariant (each check before the next delegatecall
  then failed; > 67 min). Specs now come first past the cap: 17 s. infer_cap.sol.
- SOUNDNESS, closed by a8823b60: c.f() on an interface-typed value was resolved to any library
  function f whose first parameter has that type, without a using directive; the library's
  summary havocked nothing, dropping the external call's reentrancy. member_vs_library.sol.
- Closed by 40d344ea (liq report): @custom:unbounded on an opaque spec function makes its
  applications mathematical integers, so a reveal equates body and application everywhere
  (a recursive sum of unconstrained terms had no equation past uint256). opaque_unbounded.sol.
- Open: failing obligations under quantified invariants still cost the full timeout plus splits
  (z3 gives no model, so wrong variants stay unknown); grounded queries prove but cannot refute.
  Built-in per-frame call counters (__calls / __staticcalls / __delegatecalls), the
  HashLib.hashMarket alias check and assembly keccak over a dynamic array (calls area) are not
  done. (All closed in round 3 below, except refutation where a havocked array's frame fact
  must hold at every key.)

### gaps round 3 (verifier, branch verify-midnight-gaps)

- Closed by 3160064f: refutation under quantified invariants. A satisfiable grounded query is
  refined instead of given up: its model is checked against every quantified fact switched on
  (z3's evaluator; a residual it leaves undecided goes to a fresh z3 over the model's values), a
  violated universal statement is instantiated at the query's index terms where it fails, else at
  the violating values, and one that keeps failing at fresh values joins the query whole (MBQI,
  2.5 s). A model that satisfies every fact is reported as the counterexample, without the full
  query and its splits. refute.sol (wrong claims under quantified invariants, including nonlinear
  ones, now get counterexamples; ok_read is proved by refinement round 2). Still open: a frame
  fact over a havocked array that must hold at every key (multicall's loop exit,
  `forall a :: a != this ==> __delegatecalls[a] == old(__delegatecalls[a])`) keeps moving its
  violation to fresh keys and z3's MBQI times out on it whole: the two multicall wrong variants
  in alt/WrongExternalCalls.spec stay unknown (withdraw's fail).
- Closed by 3160064f: built-in per-frame call counters `__calls`, `__staticcalls`,
  `__delegatecalls`, `__valuecalls` (CALLs whose value may be nonzero) and `__callcodes`
  (mapping(address => uint256) frame ghosts, declared where a contract names one), updated at
  every high-level call, `.call`/`.staticcall`/`.delegatecall`, transfer/send and assembly
  call/staticcall. ExternalCalls.noOtherCall is now stated in full (alt/ExternalCalls.spec).
  call_counters.sol.
- Closed by 3160064f: determinism of pure functions of memory values (HashLib.hashMarket): a
  deterministic pure function whose parameters are memory structs and arrays (values that hold
  all they contain: no bytes, strings or arrays of dynamic arrays) returns equal values for
  equal arguments; `new` memory arrays and assembly that reads a memory array only as a whole
  (`mload(p)`, `keccak256(add(p, 32), mul(mload(p), 32))`) keep it deterministic (a pointer
  read elsewhere does not). That assembly hash is keccak256(abi.encodePacked(p)) for arrays of
  value types. OfferTree.newLeaf verifies without the trusted hashMarket contract (14f02c10).
  hash_array.sol.
- Closed by 3160064f (reported by acct): an `@custom:use L(args)` now checks that each argument
  lies in its parameter's type (a use at `0 - 1` assumed L's ensures at -1). use_range.sol.
- Closed by 3160064f (reported by acct): an internal call of a public function with a contract
  checks the contract invariants, which that contract's proof assumed at entry. entry_call_invs.sol.
- Perf, 607de47a: an obligation the full query leaves unknown is split for at most one timeout
  (was two), each case within a quarter of it (was a third). SOLAR_VERIFY_SPLIT=wide restores the old bound. Profile of Midnight.take with every
  spec at --timeout 20000 (SOLAR_VERIFY_PROFILE, loaded box, stopped at 45 min): 58 split
  queries cost 651 s and returned 6 unsat, 15 asserts unknown at 25 s each (382 s), refinement
  98 s. Verdicts of Midnight and AuthHarness touchMarket, multicall and updatePosition at
  --timeout 60000 are unchanged by every change of this round (one unknown in updatePosition,
  lastLossFactor == MAX ==> credit == 0, as before). In the full run supplyCollateral came back unknown at 731 s on a loaded box; alone it verifies with both bounds (one timeout: 225 s, two: 164 s, run side by side).

| --timeout 60000, merged tree, loaded box | 3160064f, SOLAR_VERIFY_REFUTE=off | 607de47a |
|---|---|---|
| Midnight.touchMarket | 37-42 s ✔ | 20-28 s ✔ |
| Midnight.multicall | 28-35 s ✔ | 17-31 s ✔ |
| Midnight.updatePosition | 150-154 s, 1 unknown | 136-154 s, 1 unknown |
| AuthHarness.touchMarket | 21-25 s ✔ | 22-30 s ✔ |
| AuthHarness.multicall | 11-20 s ✔ | 17-22 s ✔ |
| AuthHarness.updatePosition | 146-151 s, 1 unknown | 136-139 s, 1 unknown |

- Found (calls area): CallsMidnight.liquidate's liquidateCalls ensures "every address whose
  ecStatic changed is the liquidator gate or one of the market's oracles" fails in
  run-alt.sh ExternalCalls: unknown after 201 s on the shared binary at 68db8d83 (16c2e74f's
  spec), and on 607de47a z3's integer race finds a model of the full query in 29 s (a
  counterexample, not a refinement artefact). PORT.md lists it as verified (liquidate 49 s, binary
  of 23:48): a later spec or verifier change broke it; not investigated further here.
- Open: sharing a function's path prefix incrementally across its obligations (each query
  still re-sends its guard), and racing the bitvector lowering earlier for nonlinear goals.
  (Both addressed in round 4 below.)
- Open (acct asks): Real/rational ghosts and a ghost constant with divisibility assumptions
  (SumOfCredits), transaction-boundary invariants (zero at the end of the outermost call), and
  liveness up to a program point (succeeds-if before SafeTransferLib's final call).
- Open: direct popcount bit-blasting (the stage lemmas in BitmapHarness still carry it) and
  storage-read hooks (MarketNotReadBeforeCreated).

### gaps round 4 (verifier, branch verify-midnight-gaps)

- Closed by 6c9bcde7: refutation of claims over an array a loop havocs and frames at every key
  but a few (`forall a :: a != this ==> d[a] == old(d[a])`). A model that violates such a fact
  at a fresh key again is refined with its strengthening `d == store(old(d), this, d[this])`
  (`ground::frame_strengthening`) rather than the whole quantifier; its models are checked
  against every fact as before, and unsat under a strengthening proves nothing (the facts come
  back whole). multicall's two wrong variants in alt/WrongExternalCalls.spec now fail with
  counterexamples in 5 s (unknown after 79 s before). refute_frame.sol.
- Perf, 9f6b343c: nonlinear goals (a product of two non-constant terms or a division by one,
  through the definitions they reach) start the race after 1 s with its full budget instead of
  after the incremental z3's eighth. The grounded query first gets 3 s (take: 588 of 593 grounded
  proofs under 3 s; each of its 16 unprovable grounded queries cost the whole 10 s plus 2.5 s of
  MBQI); the rest of its budget, refinement included, runs on the main z3 while the race runs
  (`Smt::check_begin` / `check_end`), only for obligations the incremental z3 leaves unknown.
- Fixed in 9f6b343c: the racers. This box has no cvc5 or bitwuzla on PATH, so every race so far
  was z3 alone (int and bitvector). With them installed (SOLAR_VERIFY_CVC5,
  SOLAR_VERIFY_BITWUZLA), cvc5 rejected every Midnight transcript (a constant array of a struct's
  zero constant, symbols starting with `@`, constant arrays without --arrays-exp); it now gets a
  rewritten script. bitwuzla, which takes no quantifiers, now gets quantified lowerings without
  their quantified assertions (a weakening: its unsat proves, its sat is ignored). On the hard
  supplyCollateral invariant check below cvc5 is unknown at 60 s, so the full run still uses z3
  only.
- Measured, not changed: sharing the path prefix. The incremental z3 already holds each
  function's definitions and path conditions; a query asserts one guard literal and the goal.
  What is re-sent is the transcript to each racer process: 0.72 MB for take, 0.09 s for z3 to
  read. Racing on the transcript without its scopes (one solver per path, no push) is worse:
  supplyCollateral's settlement-fee invariant before the transfer is unsat in 17.5 s with the
  scopes and unknown at 60 s without (z3's non-incremental preprocessing). That check is costly
  by itself, not by its prefix: 271k equalities from array and datatype theory combination, 386
  quantifier instances; its grounded form takes 40-45 s; its time over z3 seeds 0-3 is 17.5,
  3.2, 15.3, 12.7 s (another check: 14.3, 26.5, > 60 s), so supplyCollateral's verdict at
  --timeout 60000 depends on the box's load.
- Found: updatePosition's and withdraw's `lastLossFactor == MAX ==> credit == 0` and take's
  unknown asserts were closed by the acct and auth spec changes merged since round 3 (AcctLemmas
  uses at updatePositionView, take's per-party split asserts): on the tree of 2e9a686f with the
  round-3 binary, updatePosition verifies in 43 s, withdraw in 56 s, take in 448 s (805
  obligations; 134 s of it grounded queries that time out). No verifier change was needed.
- Found: liquidate's LiquidationProfitability / LiquidationBoundedByLIF asserts (lif bounds, the
  mulDiv rounding steps) were missing their lemmas in the merged tree (LiqLemmas.LiqMulDiv reached
  only the liq harnesses; the goals named opaque mulDivDown/Up applications with no definition).
  Closed spec-side by 911c0663. Still open in liquidate (full run on bbd9b14b, 20 min): the
  bitmap loop invariant and four acct asserts after the seizing branch (withdrawable, lossFactor
  >= aLf, the loss-factor iff total-units drop, the liqFrameId totalUnits frame), each unknown
  after the full race and splits; not diagnosed further here.
- Not reproduced: the round-3 liquidateCalls failure (CallsMidnight.liquidate in run-alt.sh
  ExternalCalls). On the tree of 2e9a686f it verifies with the round-3 binary (45 s) and with
  9f6b343c (51 s), as does Midnight.liquidate there (47-48 s): no spec bug.

### liquidate and supplyCollateral in the merged tree (branch verify-midnight-liqfix)

Diagnosis, on SMT dumps of the merged tree (`--dry-run --dump-smt`, each query cut out with its
persistent context and run with z3 seeds 0-3): the five open liquidate obligations and
supplyCollateral's flipping assert did not lack facts. Every one is unsat; what stalled z3 was
context the goal never needed, which the area trees have less of.

- **Narrowing casts as `mod`.** `toUint128(x)` is `require(x <= max)` then `uint128(x)`, which
  was `(mod x 2^128)` whenever the interval analysis (path-insensitive) could not bound x.
  supplyCollateral's `collateral == aColl + assets` (the cast of `oldCollateral + assets`):
  seeds 0-3 gave 41.7 s, >60 s, >60 s, 11.2 s. liquidate's `withdrawable == acctW + repaidUnits`
  (the cast of repaidUnits): 14 s / 13 s / >60 s / >60 s; the same query with that one `mod`
  replaced by its argument: 0.5 s. Fixed in the verifier (c39c8fa4): such a cast is named, with
  `lo <= x <= hi ==> cast == x`. After it: supplyCollateral's assert 0.5-0.8 s on every seed,
  withdrawable 0.5 s, the liqFrameId total-units frame 0.3-0.7 s (was unknown).
- **`int2bv` of an integer term in the loop.** clearBit's `~(1 << i)` is encoded `-x - 1`, and
  the bitvector view had no case for unary minus, so the mask became `int2bv` of an integer
  term; every later query in the loop body (the invariant's preservation, its steps) then ran
  60 s unknown, and the same queries without those lines were unsat at once. Fixed: unary minus
  lowers to `bvneg` (interval.rs).
- **Bitvector facts poison integer goals after the loop.** The loop leaves twins (`x =
  bv2nat(x#bv)`, for collateralIndex too) and the cleared-bit definitions in the context; z3
  bridges each to integers in every later query. liquidate's rounding asserts (LiquidationProfitability)
  took 7 s to over 60 s by seed with them and 1.7-2.2 s without. Fixed in the race: z3(int,nobv)
  gets the integer query without asserted facts that mention bitvectors (never a path guard),
  a weakening whose unsat proves and whose sat is ignored. Also: a raced obligation cost a fixed
  ~20 s (3 s grounded try, the incremental z3's 7.5 s, a second 10 s grounded try, only then the
  race's answer); the main z3 now stops as soon as a racer has proved the obligation (its check
  is interrupted with SIGINT; the second grounded try watches the race), so such obligations cost
  what the fastest solver takes (8-13 s on the loaded box instead of 20 s).
- **Spec stepping stones** (8bc924eb), for the queries that stayed slow: the loss factor and total
  units are final before the seizing branch, so `lossFactor >= aLf` and the iff are asserted
  there (0.4-2 s on every seed; at the end they were 6 s to unknown and unknown on every seed),
  and the NoDebt loop invariant gets one fact per step of the single-bit iteration (`i ==
  collateralIndex`, `clearBit(_collateralBitmap, i) == 0`, the bad debt value): its preservation
  then takes 0.2 s (15-30 s standalone and 46-70 s in runs without them).

Not a missing lemma or an interference between areas' specs: each area tree proves these
obligations because its context is smaller (acct tree: 20-30 s each through the race; liq tree:
the loop invariant 40 s), i.e. they were marginal there too.

liquidate alone (`--only Midnight.liquidate --timeout 60000`, 5-CPU hosted box, two runs at once):
bbd9b14b's tree and binary: unknown (5 open, 20 min); casts and bvneg only: verified, 1077 s;
with the steps: 977 s; with z3(int,nobv) and the race watching as well: 617 s without the steps,
546 s with them. Wrong variants (each in its own tree, mx copies of the specs): `i ==
collateralIndex + 1`, the bad debt without its floor, `clearBit(...) == 1`, `lossFactor > aLf`
before the branch, `withdrawable == acctW + repaidUnits + 1`, and supplyCollateral's `collateral
== aColl + assets + 1`: see PORT.

## calls

- **CLOSED (frame ghosts, 8dd35436): ExternalCalls counts per frame.** **Ghosts are havocked by every non-view external call, so per-frame call counting is not expressible.**
  Certora's ExternalCalls/Reentrancy/ReentrancyView count CALL/STATICCALL/DELEGATECALL and SLOAD/SSTORE
  per frame with opcode hooks (callees unresolved). A contract ghost counter `callsTo[t]` is lost at the
  next external call (vc.rs external_call havocs every state variable, ghosts included), so take's "loan
  token called exactly twice" cannot be stated. Asked: frame-local ghosts (not havocked by external calls,
  arbitrary at entry), or built-in per-frame counters `__calls[a]`, `__staticcalls[a]`,
  `__delegatecalls[a]` and a store-after-call flag, the hook equivalents.
- **CLOSED (8dd35436; host functions still not nameable, so OfferTree's wf is spelled out as a macro).** **A library loop invariant cannot name the host contract's storage** (worked around with an opaque predicate defined at the call; see the quantified-step item). HashLib.isLeaf's loop needs
  `!node(leafHash) ==> !node(currentHash)` over OfferTree's `tree` for membershipSoundness; when the
  library is inlined into OfferTree the spec still resolves names in the library ("unknown identifier
  tree"). Repro: harness/OfferTreeMembership.sol with alt/OfferTree.spec.
- **CLOSED (8dd35436): newLeaf is modelled. Two calls of a pure function with a loop (hashMarket) are not known to agree after their loop cuts; alt/OfferTree.spec states hashMarket's determinism as a trusted contract over an opaque function.** **HashLib.hashMarket is not modelled**: "write through memory reference collateralParamsHashes, which may
  share its memory with another reference" (HashLib.sol:156: a fresh `new bytes32[](n)` written in a loop,
  then hashed by assembly keccak256 over the array's memory). Blocks HashLib.hashOffer, OfferTree.newLeaf
  and hashOffer.
- **Created market facts at later calls.** CreatedMarkets.spec proves each collateral entry well formed where
  touchMarket creates the market. A later call names the market by value; that it equals the created one
  follows from id injectivity, but a Market (dynamic array inside) cannot be quantified over and its
  abi.encode is not injective in the model, so liquidate cannot use those facts. NoDivisionByZero assumes
  them at liquidate's entry (as Certora's summaries do).
- **CLOSED (capped at 10 s).** **Advisory "no execution can return" check burns the full --timeout** with quantified invariants:
  OfferTree.isEmpty takes 61s at --timeout 60000 and 1.2s at --timeout 1000, same verdict.
- **CLOSED (7cf66b74).** **keccak256 of a string literal is not one term.** With bytes32 constant OK = keccak256("ok"), an interface
  ensures result != OK does not refute require(cb() == OK) (counterexample); with OK = bytes32(uint256(7)) it
  verifies. Midnight's CALLBACK_SUCCESS and LIQUIDATION_LOCK_SLOT are such constants: the Reverts callback rules
  get counterexamples, and tExchange/tGet slots may not match. Repro: alt/Reverts.spec (repay, flashLoan).
- **WORKED AROUND: an opaque bit predicate (CallsBitLemmas.bitOf) with proved clearBit/zero lemmas makes the loop step propositional; the Reverts oracle rules verify.** **clearBit loop step.** Even at one knob index K, the isHealthy/liquidate loop invariant "bit K of the loop
  copy implies bit K of the stored bitmap" is unknown at 60 s, with UtilsLib.clearBit inlined or opaque plus the
  proved lemma CallsBitLemmas.clearBitKeeps (26 s) applied by @custom:use. Same root as the liq section's
  clearBit item.
- **old() cannot name a local** ("unknown identifier id" for old(position[id][u].credit)), and a spec cannot
  evaluate IdLib.toId ("unknown identifier SSTORE2_PREFIX"), so "every user's position" before take cannot be
  stated; the Reverts gate rules snapshot the buyer's and seller's positions in ghosts instead.
- **Ghost variables cannot have struct values** (mapping(... => Position)), so storage cannot be snapshotted
  wholesale; Reentrancy asserts at each write statement instead.
- **touchMarket's loop reaches ghosts (frame ghosts too; ExternalCalls adds ecCalls == old(ecCalls) loop invariants there)**: ghosts set before touchMarket are unknown after it, though touchMarket
  writes none of them; ReentrancyView's flags therefore start after touchMarket.
- **Quantified induction steps over keccak terms**: forall a, b :: node(keccak256(abi.encode(a, b))) ==> ...
  is "incomplete quantifiers" though each ground instance proves in 1.4 s (OfferTreeMembership.nodeStep vs
  nodeClosed), and the instance HashLib.isLeaf's loop needs is not found by E-matching.

## math

- Unchecked int256 negation `-x` is encoded as `(- (mod (+ (- x) 2^255) 2^256) 2^255)` even where
  the requires bound x: wrapr takes its interval from the type, not from path facts. A recursive call
  `wExp(-x)` then instantiates the callee's contract at the mod term, and an ensures over `-x`
  was unknown at 60 s. Workaround: specs/Math.spec writes `int256(0 - x)` (the same wrap form);
  proves in 1.5 s. Closed by 6cb0f4a0 (the wrap is an ite at the minimum). Repro: a library fn with `requires -1e20 <= x && x <= 1e20`,
  `ensures x < 0 ==> result == 1e36 / F(-x)`, body `unchecked { if (x < 0) return 1e36 / g(-x); return g(x); }`,
  g with contract `result == F(x)`, F TickLib.wExp's formula.
- A call argument written `x + 1` and the spec `x + 1` of a lemma did not meet (w1 == wOf(x + 1)
  unknown at 60 s); binding `int256 x1 = x + 1;` first proves in 2 s (TickToPriceRules).
- apply_specs.py needs text after a tag, so `@custom:opaque` is written with a note after it.
## Health and liquidation (area: liq)

- **Two-state properties across external calls (liquidationLockNeutral, liquidationLockedPreserved,
  liquidationLockClearedAtBoundary, notLiquidationLocked).** An external call havocs all state, ghosts
  and transient storage included, then assumes the one-state invariants, so "the lock of (id, user)
  after the call equals its value before" cannot be carried across take's callbacks: take sets the
  seller's lock, calls out, and restores it only when it was clear. Certora proves it by induction
  (assume every external call preserves the lock, prove every method does). Needed: a contract tag
  such as `@custom:call-stable R` (R two-state, a preorder such as `old(e) == e`): every public
  function proves R(entry, exit), and each non-static external call assumes R(before, after).
  `@custom:lock-stable` does this only under a reentrancy guard, which Midnight does not have.
  Closed by 6cb0f4a0 and a8823b60: `@custom:call-stable R` as asked (reflexivity and
  transitivity checked; R may not name msg or balances), carried into loops whose bodies call out
  (R from loop entry is a candidate invariant) and across summarized library calls whose own
  writes miss R's state. MidnightLock.touchMarket, flashLoan, repay, claimContinuousFee verify.
- **Spec-level sums over the collateral bitmap (Healthiness, RealizableBadDebt,
  RealizableBadDebtLiquidate, MaxRepaidHealthy, PostDropRealizableBadDebt, and isHealthy in
  Liquidate).** Health and realizable bad debt are sums over the set bits of a borrower's bitmap.
  An opaque recursive pure spec function over (uint256[128] collateral, bitmap) revealed one step
  per iteration works (repro: an opaque `sum(uint256[8] c, uint256 n)` with a loop invariant
  `t == S.sum(coll, n)` verifies). Blockers:
  1. (Fixed on verify-midnight-gaps 8dd35436.) Opaque recursion was not checked to be well-founded:
     `function bad(uint256 n) ... { return S.bad(n) + 1; }` marked `@custom:opaque`, revealed once,
     proved `1 == 2`. A reveal of a recursive opaque function now needs `@custom:decreases`.
  2. An opaque recursive pure function with a fixed-array parameter and `@custom:ensures true`
     overflows the stack (still open); without the ensures its own row reports "recursive call needs
     requires/ensures".
  3. (Fixed on verify-midnight-gaps bb4c86d9 with `1 << i` in specs.) The loop step needs
     `clearBit(bm, msb(bm)) == bm - (1 << msb(bm))`; it was unknown with `2 ** i` (Int/bitvector mix).
     With clz modelled exactly, `msb(bm) == msbOf(bm)` for a 128-case ternary msbOf proves at once.
     Not retried in the sum setting for lack of time.
  4. The loop invariants that tie isHealthy's and liquidate's loops to the sum are statement specs in
     src/Midnight.sol but the sum lives in a harness library, so src/Midnight.sol alone stops
     resolving; spec-only libraries visible to every file would fix this. Closed by 611e4dbb
     (`@custom:spec-import`).
  Round 4: closed for every rule. With LiqSpec.sum and the seizing lemmas of harness/LiqSeize.sol
  (each proved in isolation in 0.1-2 s, alt/liq-seize.spec), Healthiness, MaxRepaidHealthy,
  RealizableBadDebt(Liquidate) and PostDropRealizableBadDebt prove on liquidate in 23-54 s and on the
  other entry points in 1-70 s. What made liquidate tractable: the mulDiv chains moved out of
  liquidate into lemmas whose requires are exactly the fits liquidate's own calls establish, so
  liquidate's queries only instantiate them.
- Pure-call linking: a code call `TickLib.tickToPrice(mid)` returns a term unrelated to the spec
  application `TickLib.tickToPrice(mid)` (an uninterpreted function). PriceToTick needs it: the
  binary search's invariant (`high == 6744 || tickToPrice(high) >= price`,
  `low == 0 || tickToPrice(low - 1) < price`) lives in src and can name only src functions; a
  harness lemma over `TickLib.tickToPrice` (monotone, proved from tickToPriceOf) would then finish
  all four rules.
- A view call made from inlined library code is not tied to the same call made by the host
  (deterministic_view returns early in_library()), though the library runs in the host's context.
  Repro: `library LV { function g(address a, bytes32 id, uint256 x) internal view returns (uint256) { return IV(a).f(id, x) + 1; } }`,
  `contract C { function t(address a, bytes32 id, uint256 x) internal view { uint256 u = LV.g(a, id, x); uint256 v = IV(a).f(id, x); /// @custom:assert u == v + 1 } }` fails.
  Blocks TakeAmountsLibInvertibility (TakeAmountsLib reads midnight.settlementFee this way).
- **Reveal of a recursive opaque sum only in range.** Since 34efb932 a reveal equates an opaque
  function's body with its application only when the body's value fits the return type. For a sum
  (sumUp(ps, c, b) = b == 0 ? 0 : contribUp(...) + sumUp(ps, c, b - (1 << msbOf(b))), returning
  uint256) the model can always make the body exceed 2^256 - 1, so no reveal yields the recursion
  equation: right after '@custom:reveal LiqSpec.sumUp(ps, coll, prev)' the equation itself has a
  counterexample (alt tree liq-sum, MidnightSum.realizableBadDebtOf). Agent 7 is adding
  @custom:unbounded (applications are mathematical integers; code may not call the function).
- **Call-stable through library calls and loops** (MidnightLock): fixed by agent 7 in a8823b60.
- **old() across market creation.** touchMarket's IdLib.storeInCode runs create2 with non-constant
  initcode (the SSTORE2 prefix plus abi.encode(market)), which the verifier treats as an outside call
  that may change any state, so in liquidate the entry state (old) is not comparable with the state
  after touchMarket: frame asserts against old() are unknown at 70 s. The liq specs compare with ghost
  snapshots taken right after touchMarket instead. The initcode only returns its data; modelling a
  create2 whose initcode is a known prefix followed by data as quiet would restore old().
- Round 3: old() is comparable across touchMarket now (quiet create2): take's NoDebt step asserts
  `position[ndId][ndUser].debt <= old(position[ndId][ndUser].debt)` and the lock against its old()
  prove. The ghost-snapshot frame form in Liquidate.spec is no longer needed for that reason.
- **Invariants that read the liquidation lock are slow.** (Round 3: on 7a2a3254 the frame-trivial
  checks prove in seconds, e.g. claimContinuousFee 4 s, and multicall in 7 s with the invariant as its
  loop invariant; take and liquidate stay open, see PORT.) MidnightNoDebt's invariant
  `liquidationLocked(i, u) || (bitmap == 0 ==> debt == 0)` (lock = tload at keccak256(abi.encode(id,
  user, slot))) is unknown at 60 s before the external call in functions that never touch positions
  or locks (multicall, claimContinuousFee, withdraw), both quantified and over ghost indices, while
  the 13 functions without such a call prove at once.
- **Quantified frames over storage time out.** `forall bytes32 i, address u :: position[i][u].credit ==
  old(position[i][u].credit)` in liquidate: unknown at 70 s plus five 25 s splits each; the same
  claim over ghosts nothing writes (arbitrary, hence universal) proves in seconds.

- **Recursive lemmas cannot be used** (liq, round 3). A lemma proved by recursion (function-level
  @custom:decreases, calling itself on a smaller argument) is rejected at every @custom:use:
  "lemma `lem` is used by a function it reaches: a cyclic proof is not allowed". Repro:
  `library S { /// @custom:opaque /// @custom:unbounded /// @custom:decreases n
  function sum(uint256 n) internal pure returns (uint256) { return n == 0 ? 0 : sum(n - 1) + n; }
  /// @custom:ensures sum(n) >= n /// @custom:decreases n
  function lem(uint256 n) internal pure { /// @custom:reveal sum(n)
  if (n == 0) return; lem(n - 1); } }` and `contract C { function f(uint256 n) public pure {
  /// @custom:use S.lem(n)
  n; } }`. The measure makes the recursion well-founded, so the use could be allowed. Worked
  around: the sum lemmas (LiqSpec.bitPoint, collPoint, zeroSum, sumNonNeg) are proved by a loop
  from 0 to n with the induction step as the loop invariant (each 1-25 s).
- **A stored clearBit value vs the spec's UtilsLib.clearBit** (liq, round 3). In withdrawCollateral,
  right after `_position.collateralBitmap = _position.collateralBitmap.clearBit(collateralIndex)`
  with a ghost `cbPrevBm` taken before it, `_position.collateralBitmap == UtilsLib.clearBit(cbPrevBm,
  collateralIndex)` is unknown at 30 and 60 s (so is every bit fact that needs it); the same
  equality for a code local (`e = UtilsLib.clearBit(b, k)`, then assert) proves at once. With
  clearBit opaque by its exact contract (alt/liq-bitmap.spec, as alt/Reverts.spec does) both sides
  are one term and withdrawCollateral verifies in 1 s.
- **countBits' SWAR slows every later query on its path** (liq, round 3). supplyCollateral calls
  `UtilsLib.countBits(newCollateralBitmap)` in a require; inlined, its 128-bit multiply makes
  trivial asserts after it (`position[id][onBehalf].collateral[collateralIndex] == oldCollateral +
  assets` right after that write) unknown at 30-60 s. A contract with only its zero case
  (`@custom:succeeds-if true`, `@custom:ensures x == 0 ==> result == 0`; callers keep pure-call
  linking) brings supplyCollateral to 1 s. Such a contract cannot also say `result == countBits(x)`
  (in its own proof the application is uninterpreted: z3(bv) finds a model), and `old(x)` in it is
  refused once succeeds-if carries it into specs ("old() is only allowed in postconditions").

- **Internal solver error reported as a failed check** (liq, round 3, rebuilt binary). In a full
  MidnightLock run on the loaded box, supplyCollateral's call-stable checks, including the reflexivity
  check (a tautology), failed with "solver returned internal solver error: (error "line 1611 column 7:
  push canceled")"; alone, the function verifies in 6 s. The error looks like a cancelled push in an
  incremental session; it should count as unknown and be retried, not be reported as a failed spec.
- **NoDebt in take: an assert right after the last callback is unknown** (round 3; closed in round 4: asserting the invariant before the seller callback and at the end of its block, instead of right after the if, proves; take ✔ in 3 min). Round 3's note: In take,
  `ND_INV` asserted right after the seller callback (where the call's havoc has just re-assumed the
  contract invariant) comes back unknown at 120 s (alt/liq-nodebt.spec; harness/Liq.sol
  MidnightNoDebt.take, 6 min). Every other step of take proves, and which check stays open changes
  from run to run.

- **A failed assert is still assumed after it** (liq, round 4; by design, "proved, then assumed").
  In a file of several wrong variants, a later one is proved from an earlier failed one (a half-cap
  variant of liquidateAtCapRestoresHealth proved after "every liquidation restores health" failed).
  Each wrong variant of this area runs alone (alt/*-wrong*.spec), and reachability probes likewise.
- **old() of a lock read after take's callbacks** (liq, round 4). In take,
  `fixedPrices() && seller && !old(liquidationLocked(stId, stUser)) ==> !liquidationLocked(stId, stUser)
  && (debt == 0 || debt <= S)` at the exit comes back failed without a reason, while
  `seller ==> wasLocked == old(liquidationLocked(stId, stUser))` at the first callback and the same claim
  with `!wasLocked` at the exit prove (alt/liq-stay.spec). A 30-line contract with the same shape
  (keccak-slot tload/tstore in a library, one external call, the old() claim at the exit) verifies,
  so this is not reduced to a minimal repro; it reads as a solver-budget case of take's queries.

## auth (roles, authorization, market invariants; branch verify-midnight-auth)

- Market-level hash injectivity is out of reach: `toId(a) == toId(b) ==> a.maturity == b.maturity`
  returns unknown, because toId hashes `abi.encodePacked(SSTORE2_PREFIX, abi.encode(market))`, a
  packed encoding with a dynamic value inside (solar-verify only knows injectivity for same-width
  packed preimages; here the prefix is a constant of fixed length, so it is injective). Repro:
  `function f(Market memory a, Market memory b) external pure returns (bool s) { s = IdLib.toId(a)
  == IdLib.toId(b); /// @custom:assert s ==> a.maturity == b.maturity }`. Midnight.spec therefore
  keeps one `@custom:assume mdMat[id] == market.maturity` at touchMarket's return (Certora's
  summaryToId requires the same). Re-tried on 7a2a3254 (after the ground hash-injectivity change):
  the repro now gets a counterexample (abi.encode of a struct with a dynamic array is not injective
  in the model), and without the assume `touchMarket(m); assert m.maturity <= block.timestamp +
  3153600000` (a Probe contract inheriting AuthHarness) is unknown, while with it it proves in 19 s;
  take's `timeToMaturity <= 3153600000` step rests on it. Asked: injectivity of keccak256 over
  `abi.encodePacked(constant prefix, abi.encode(struct with dynamic arrays))`.
- No quantification over structs with dynamic arrays: CreatedMarkets' invariants over every
  Market are proved at creation, per visited collateral entry (see PORT.md).
- No storage-read hooks: MarketNotReadBeforeCreated is not ported.
- Two-state properties across an external call are not expressible (every call havocs all
  state, ghosts included, keeping only the invariants): monotonicity and "after f returns" rules
  are proved per frame, with ghost mirrors.
- **CLOSED (capped vacuity check; setters 11-25 s with auth specs alone on 7a2a3254).** Perf: with the merged specs (~60 quantified contract invariants), the "can this function return
  at all" query of every function runs to --timeout (unknown under quantifiers): a setter takes
  64 s at --timeout 60000 and 7 s at 5000 (binary of 22:16, before 9a944e4b's vacuity bound).
- **CLOSED (7a2a3254: AuthHarness.multicall 10 s).** Perf: Midnight.multicall (a loop around delegatecall) does not finish in 13 min with
  inference: Houdini checks the contract invariants as loop-invariant candidates, and failing
  candidates under quantifiers burn the full timeout.
## acct (accounting and fees)

- SumOfCreditsAxiomatic (all six rules): the invariant sums each lender's credit rescaled to the
  current loss factor, credit * (MAX - lossFactor) / (MAX - lastLossFactor), a rational per user.
  Certora keeps credit * PRECISION / (MAX - lastLossFactor) exactly in a ghost, with PRECISION a
  free ghost assumed divisible by every factor it meets (sound per finite trace: PRECISION = lcm).
  solar-verify ghosts are integers and start at zero, so neither an exact rational per-user ghost
  nor a ghost constant chosen per execution exists; an integer upper bound loses up to
  (MAX - lossFactor - 1) / PRECISION per update and the sum invariant no longer closes. Needs a
  Real/rational ghost sort, or an uninterpreted ghost constant with an @custom:assume per factor.
- Solvency (all four): needs (1) a token model: Certora replaces transfer/transferFrom by a CVL
  ERC20; here it would be ghost balance updates at each SafeTransferLib call site (exact-transfer
  assumption, as in Midnight's token requirements); (2) per-token sums over market ids, which
  attribute each withdrawable/collateral write to the market's loan/collateral token: needs the
  id-to-market link across transactions (Market-level hash injectivity; the auth area assumes it
  for maturity, mdMat); (3) transaction-boundary (weak) invariants for the pending fee receipt and
  the flash-loaned amounts (repay credits withdrawable before its callback and transferFrom):
  solar-verify's contract invariants hold before every external call, and nothing expresses "zero
  at the end of the outermost call".
- LossFactor.withdrawDoesNotRevert, LossFactor.liquidateLossFactorDoesNotRevert: liveness of a
  function that ends with SafeTransferLib's low-level token call; succeeds-if covers the whole
  function and a low-level call to another account may revert (Certora summarizes the transfers
  as non-reverting NONDET). Needs liveness up to a program point, or a trusted non-reverting
  summary for SafeTransferLib.

- PriceToTick, what was tried (harness/PriceToTickRules.sol is ready, not in targets): with the
  loop invariants `low <= high && high <= 6744`, `high == 6744 || TickToPriceRules.priceAt(high) >= price`,
  `low == 0 || TickToPriceRules.priceAt(low - 1) < price` on TickLib.priceToTick's `while`, and the
  `@custom:use`s argOfValue/wLink/wBound at its `if` and ceilMul at its `return`, the rules' own
  assertions proved and only loop preservation stayed unknown (code value of tickToPrice(mid) vs
  priceAt(mid)). Naming harness functions in src specs is not viable anyway: a `@custom:use` of a
  contract the run does not load counts as ghost code making an external call, which stops every
  run importing TickLib. With pure-call linking the invariants can name `tickToPrice(t)` itself.
- A spec function's body inlined from another contract's specs is evaluated in the caller's scope:
  `TickToPriceRules.priceAt(t)` named from TickLib needed its body to qualify `TickToPriceRules.wOf`.
  And `C.f(...)` in a spec resolves for a library C but not for a contract C ("unknown identifier").
- Closed by c120ec91: view calls from inlined library code (TakeAmountsLibInvertibility now proves,
  in its split form, on a binary with that fix). Still open for PriceToTick: a call of
  TickLib.tickToPrice (with its contract, reaching the recursive wExp) is not linked to its spec
  application, and ghost code (a lemma) may not call the recursive wExp; a function-level
  termination measure would unblock both.
- Performance (acct): with the shared binary at 39475208, MidnightAcct.claimContinuousFee in the
  trimmed alt tree (alt/acct.spec: math, auth, acct specs) ran 87 min at --timeout 60000 and returned
  unknown on nearly every obligation, including trivial ones (msg.sender == old(feeClaimer), role
  mirror invariants); in the full tree 47 min, 56 of 169 unknown. The same function with only the
  acct specs (first pass, ~10 invariants) verified in 3.5 min. Every function that runs touchMarket
  (its collateral loop) carries ~40 quantified contract invariants into each obligation; this blocks
  every contract-level acct rule (take, withdraw, repay, liquidate, claims, collateral). Box load was
  7-13 on 4 CPUs throughout.

- Perf (binary of 01:59, box at load ~8): AuthHarness.updatePosition does not finish in 30 min on
  the merged tree at --timeout 30000 (~270 obligations) or in 15 min on the auth specs alone at
  --timeout 10000. On the auth specs alone with the lemma uses removed, at --timeout 5000, it ends in
  726 s with 48 of 147 obligations unknown. Trivial asserts are among them (roleTs[id] == 0 at
  touchMarket's creation point), so the time is per-query cost under ~45 quantified invariants, not
  the lemmas. The 23:48 binary did the same run in 133 s on a lighter box. Suggested to the
  verifier owner: check all invariants of one exit or call point in one query, and split only
  when it is not unsat.
- The mulDiv facts are now one @custom:use each (MulDivLemmas' guarded ResidualBound and
  ArgumentLesserThanDenominatorB, proved), not broadcasts. Broadcasts over contract-level
  functions instantiate at every mulDiv term.

- Closed by 3cd0b21c: tickToPrice's calls link to its spec application (its custom-error require
  made it look like a pointer call), and wExp's function-level decreases lets ghost code call it
  and prove succeeds-if through the recursion. PriceToTick's 4 rules now prove. Remaining quirk: a
  @custom:use of a no-argument lemma that calls tickToPrice (tickToPriceAtMax) after an inlined
  priceToTick was refused as cyclic; the rules call tickToPrice(6744) instead.
- Performance (acct), retried on the shared binary built 03:40 (fixes up to a39d2aa4): the same
  MidnightAcct.claimContinuousFee run (alt/acct.spec, --timeout 60000) took 85 min, 55 of 167
  obligations unknown (no counterexample), as before the fixes.
- With the batched invariant check (verify-midnight-gaps binary of 03:20, a39d2aa4) on the merged
  tree (435 tags on Midnight.sol), AuthHarness.updatePosition still gives no result in 30 min at
  --timeout 30000 (box at load ~9). The credit getter takes 3.2 s. The other heavy functions
  (withdraw, take, liquidate, supplyCollateral, withdrawCollateral, flashLoan, multicall) were not
  reached.
- Shared binary of 03:40 (a39d2aa4), auth specs alone, --timeout 10000, load ~12:
  AuthHarness.withdraw ends in 1412 s with 52 of 204 obligations failing. Trivially true ones are
  among them: the OA_AUTH assert right after withdraw's own authorization require, and roleTs[id]
  == 0 at touchMarket's creation point. So these are solver unknowns under load, not
  counterexamples. withdraw stays open.
- Shared binary with d9eed327 (Houdini without MBQI), auth specs alone, --timeout 10000:
  AuthHarness.multicall now ends in 965 s (it did not finish in 13 min before), but fails 90 of
  131 obligations (150 unknowns, 7 counterexamples). Every contract invariant fails "must hold
  before an external call" at the delegatecall: Houdini drops the quantified invariants as loop
  candidates. They hold trivially at the head, since the loop body writes storage only through the
  external call, after which the invariants are assumed. Reported to the verifier owner: carry the
  contract invariants through such loops without Houdini. flashLoan's two loops around token calls
  are the same shape.
- Shared binary at 6cb0f4a0, auth specs alone, --timeout 10000, load 7-12. AuthHarness.touchMarket
  ends in 885 s with 46/144 obligations unknown. It verified in 95 s at --timeout 30000 with the
  23:32 binary. updatePosition: 1017 s, 100 of 149 unknown. Trivially true checks are among the
  unknowns (feeSetter == roleFeeSetter preserved, roleTs[id] == 0 in the creation branch), so the
  shared path context is what is expensive. multicall: no result in 25 min (it ended in 965 s with
  d9eed327). Reported to the verifier perf owner.
- a8823b60 (shared binary): AuthHarness.touchMarket still unknown on 46/144 (906 s, auth specs
  alone, --timeout 10000). A bisect run with the 23:32 binary on today's auth tree was stopped
  unfinished at the lead's request (contract-level runs paused).

- Closed by 3160064f (use_range.sol): SOUNDNESS (verifier): `@custom:use L(args)` bound each argument to
  L's parameter without checking that it lies in the parameter type's range (vc.rs use_lemma), while
  L was proved only for in-range values. A use whose argument is negative or >= 2^256 on some path
  assumes L's ensures where they may be false and makes that path vacuous; only a function whose
  every path dies gets the vacuity warning. Repro (verifies, with only that warning):

  ```solidity
  library L {
      /// @custom:ensures x >= 0
      function nonneg(uint256 x) internal pure {}
  }
  contract C {
      /// @custom:ensures false
      function f() public pure {
          /// @custom:use L.nonneg(0 - 1)
          return;
      }
  }
  ```

  Fix: prove each argument in range as one more precondition of the use. The acct uses
  (AcctLemmas) guard every argument that can leave uint256 (`c ? x : 0`), or sit after the checked
  code that computed it, so they stay sound on the current binary.
- LossFactor liveness (withdrawDoesNotRevert, liquidateLossFactorDoesNotRevert) is now stated per
  operation (specs/LossFactor.spec): every reverting operation on the path up to the token transfers
  is asserted not to revert under Certora's precondition. A verifier form of "succeeds up to this
  statement" (or a trusted non-reverting SafeTransferLib summary for one property) would state it
  directly.
- Closed by 3160064f (entry_call_invs.sol): SOUNDNESS (verifier): a public function with a contract that is
  called internally contributes its ensures, which its own proof established with the contract
  invariants assumed at entry, while the call site checks only its requires. Called from a state
  that breaks an invariant, the ensures may be false. Repro (C.f verifies; assert(b) fails at
  runtime):

  ```solidity
  /// @custom:invariant x <= y
  contract C {
      uint256 x;
      uint256 y;
      /// @custom:ensures r
      function g() public view returns (bool r) { r = x <= y; }
      function f() public { x = 1; y = 0; bool b = g(); assert(b); x = 0; }
  }
  ```

  The acct specs put no contract on a public function that Midnight calls internally
  (updatePositionView, touchMarket, isHealthy, settlementFee stay inlined); the calls area's alt
  specs do (isHealthy, updatePositionView).
- Perf (verifier, take): checked arithmetic the interval analysis cannot bound gets a fresh name
  (vc.rs `fit`, `def("arith", ...)`), while the same expression in a spec stays a term, and z3
  flattens nested products (`a * (b * c)` becomes `a * b * c`). So a spec fact over
  `buyerCreditIncrease * (fee * ttm)` never meets the code's `buyerCreditIncrease * arith`, and the
  call's own numerator fact cannot discharge a lemma precondition stated on the product (AuthFrames'
  take use of DownArgumentLesserThanDenominatorB stayed unknown in every run; it now takes the guarded
  form). Sums and differences are unaffected (both sides normalize alike).
- Perf (verifier, take): queries after take's second _updatePosition that z3 proves standalone on the
  query --dump-smt writes (extracted: 6.7 s and 45 s) come back unknown in the verifier's session at
  --timeout 60000, some at 180000; take needs --timeout 180000 (22 min). Each grounded query asserts
  the instances of every quantified fact at each key the goal reaches; in take these lines reach
  2.7 MB each (164 lines over 100 KB in one dump).
- Closed in the spec tree (round 3): tickToPrice's contract named the full price formula, megabytes
  once Math.spec's macros expand, in every query of take; it now names an opaque unbounded
  TickPriceSpec.priceOf (Math.spec), revealed where the formula is needed.
- Open regression (verifier, math), to bisect between 3cd0b21c and 7a2a3254: src/libraries/TickLib.sol's
  TickLib.wExp fails its x < 0 postcondition (unknown) on 7a2a3254 at --timeout 120000 (191 s) and
  300000 (474 s), with the origin specs as well; PORT.md recorded the file all green in 62 s on
  3cd0b21c. Repro: `run.sh src/libraries/TickLib.sol -- --only TickLib.wExp --timeout 120000`.
- Verifier (acct): a broadcast lemma is not applied under a quantified goal's own binder. With
  AcctLemmas.netFMono proved and in scope, `ensures forall address u :: netF(c[u], p[u], l[u], lf2) <=
  netF(c[u], p[u], l[u], lf1)` (preconditions included in the body) comes back sat in 2 ms, while the
  same ensures for a parameter address verifies (repro: a contract with three uint128 mappings and
  `@custom:broadcast-use AcctLemmas.netFMono`). liquidateNetCreditNonIncreasing is therefore stated for
  an arbitrary user (a ghost nothing writes) with a ground `@custom:use`, as the liq area does.
