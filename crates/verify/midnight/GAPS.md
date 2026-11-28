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

