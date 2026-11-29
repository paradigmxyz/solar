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

Open: see the end of this section.
## calls

- **Ghosts are havocked by every non-view external call, so per-frame call counting is not expressible.**
  Certora's ExternalCalls/Reentrancy/ReentrancyView count CALL/STATICCALL/DELEGATECALL and SLOAD/SSTORE
  per frame with opcode hooks (callees unresolved). A contract ghost counter `callsTo[t]` is lost at the
  next external call (vc.rs external_call havocs every state variable, ghosts included), so take's "loan
  token called exactly twice" cannot be stated. Asked: frame-local ghosts (not havocked by external calls,
  arbitrary at entry), or built-in per-frame counters `__calls[a]`, `__staticcalls[a]`,
  `__delegatecalls[a]` and a store-after-call flag, the hook equivalents.
- **A library loop invariant cannot name the host contract's storage** (worked around with an opaque predicate defined at the call; see the quantified-step item). HashLib.isLeaf's loop needs
  `!node(leafHash) ==> !node(currentHash)` over OfferTree's `tree` for membershipSoundness; when the
  library is inlined into OfferTree the spec still resolves names in the library ("unknown identifier
  tree"). Repro: harness/OfferTreeMembership.sol with alt/OfferTree.spec.
- **HashLib.hashMarket is not modelled**: "write through memory reference collateralParamsHashes, which may
  share its memory with another reference" (HashLib.sol:156: a fresh `new bytes32[](n)` written in a loop,
  then hashed by assembly keccak256 over the array's memory). Blocks HashLib.hashOffer, OfferTree.newLeaf
  and hashOffer.
- **Created market facts at later calls.** CreatedMarkets.spec proves each collateral entry well formed where
  touchMarket creates the market. A later call names the market by value; that it equals the created one
  follows from id injectivity, but a Market (dynamic array inside) cannot be quantified over and its
  abi.encode is not injective in the model, so liquidate cannot use those facts. NoDivisionByZero assumes
  them at liquidate's entry (as Certora's summaries do).
- **Advisory "no execution can return" check burns the full --timeout** with quantified invariants:
  OfferTree.isEmpty takes 61s at --timeout 60000 and 1.2s at --timeout 1000, same verdict.
- **keccak256 of a string literal is not one term.** With bytes32 constant OK = keccak256("ok"), an interface
  ensures result != OK does not refute require(cb() == OK) (counterexample); with OK = bytes32(uint256(7)) it
  verifies. Midnight's CALLBACK_SUCCESS and LIQUIDATION_LOCK_SLOT are such constants: the Reverts callback rules
  get counterexamples, and tExchange/tGet slots may not match. Repro: alt/Reverts.spec (repay, flashLoan).
- **clearBit loop step.** Even at one knob index K, the isHealthy/liquidate loop invariant "bit K of the loop
  copy implies bit K of the stored bitmap" is unknown at 60 s, with UtilsLib.clearBit inlined or opaque plus the
  proved lemma CallsBitLemmas.clearBitKeeps (26 s) applied by @custom:use. Same root as the liq section's
  clearBit item.
- **old() cannot name a local** ("unknown identifier id" for old(position[id][u].credit)), and a spec cannot
  evaluate IdLib.toId ("unknown identifier SSTORE2_PREFIX"), so "every user's position" before take cannot be
  stated; the Reverts gate rules snapshot the buyer's and seller's positions in ghosts instead.
- **Ghost variables cannot have struct values** (mapping(... => Position)), so storage cannot be snapshotted
  wholesale; Reentrancy asserts at each write statement instead.
- **touchMarket's loop reaches ghosts**: ghosts set before touchMarket are unknown after it, though touchMarket
  writes none of them; ReentrancyView's flags therefore start after touchMarket.
- **Quantified induction steps over keccak terms**: forall a, b :: node(keccak256(abi.encode(a, b))) ==> ...
  is "incomplete quantifiers" though each ground instance proves in 1.4 s (OfferTreeMembership.nodeStep vs
  nodeClosed), and the instance HashLib.isLeaf's loop needs is not found by E-matching.

## math

- Unchecked int256 negation `-x` is encoded as `(- (mod (+ (- x) 2^255) 2^256) 2^255)` even where
  the requires bound x: wrapr takes its interval from the type, not from path facts. A recursive call
  `wExp(-x)` then instantiates the callee's contract at the mod term, and an ensures over `-x`
  was unknown at 60 s. Workaround: specs/Math.spec writes `int256(0 - x)` (the same wrap form);
  proves in 1.5 s. Repro: a library fn with `requires -1e20 <= x && x <= 1e20`,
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
- **Spec-level sums over the collateral bitmap (Healthiness, RealizableBadDebt,
  RealizableBadDebtLiquidate, MaxRepaidHealthy, PostDropRealizableBadDebt, and isHealthy in
  Liquidate).** Health and realizable bad debt are sums over the set bits of a borrower's bitmap.
  An opaque recursive pure spec function over (uint256[128] collateral, bitmap) revealed one step
  per iteration works (repro: an opaque `sum(uint256[8] c, uint256 n)` with a loop invariant
  `t == S.sum(coll, n)` verifies). Blockers:
  1. Opaque recursion is not checked to be well-founded: `function bad(uint256 n) ... { return
     S.bad(n) + 1; }` marked `@custom:opaque`, revealed once, proves `1 == 2` (only the
     "no execution can return normally" warning flags it).
  2. An opaque recursive pure function with a fixed-array parameter and `@custom:ensures true`
     overflows the stack; without the ensures its own row reports "recursive call needs
     requires/ensures".
  3. The loop step needs `bm & ~(1 << i) == bm - 2 ** i` for the top bit i (UtilsLib.clearBit at
     UtilsLib.msb): unknown after 60 s inside isHealthy-shaped loops and unfinished after 15 min as a
     standalone ensures (Int/bitvector mix: `bv2nat (bvand ...)`). The msb half is fine: with clz
     modelled exactly, `msb(bm) == msbOf(bm)` for a 128-case ternary msbOf proves at once.
  4. The loop invariants that tie isHealthy's and liquidate's loops to the sum are statement specs in
     src/Midnight.sol but the sum lives in a harness library, so src/Midnight.sol alone stops
     resolving; spec-only libraries visible to every file would fix this.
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

## auth (roles, authorization, market invariants; branch verify-midnight-auth)

- Market-level hash injectivity is out of reach: `toId(a) == toId(b) ==> a.maturity == b.maturity`
  returns unknown, because toId hashes `abi.encodePacked(SSTORE2_PREFIX, abi.encode(market))`, a
  packed encoding with a dynamic value inside (solar-verify only knows injectivity for same-width
  packed preimages; here the prefix is a constant of fixed length, so it is injective). Repro:
  `function f(Market memory a, Market memory b) external pure returns (bool s) { s = IdLib.toId(a)
  == IdLib.toId(b); /// @custom:assert s ==> a.maturity == b.maturity }`. Midnight.spec therefore
  keeps one `@custom:assume mdMat[id] == market.maturity` at touchMarket's return (Certora's
  summaryToId requires the same).
- No quantification over structs with dynamic arrays: CreatedMarkets' invariants over every
  Market are proved at creation, per visited collateral entry (see PORT.md).
- No storage-read hooks: MarketNotReadBeforeCreated is not ported.
- Two-state properties across an external call are not expressible (every call havocs all
  state, ghosts included, keeping only the invariants): monotonicity and "after f returns" rules
  are proved per frame, with ghost mirrors.
- Perf: with the merged specs (~60 quantified contract invariants), the "can this function return
  at all" query of every function runs to --timeout (unknown under quantifiers): a setter takes
  64 s at --timeout 60000 and 7 s at 5000 (binary of 22:16, before 9a944e4b's vacuity bound).
- Perf: Midnight.multicall (a loop around delegatecall) does not finish in 13 min with
  inference: Houdini checks the contract invariants as loop-invariant candidates, and failing
  candidates under quantifiers burn the full timeout.

