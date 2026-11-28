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
