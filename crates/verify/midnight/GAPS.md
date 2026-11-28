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
- **A library loop invariant cannot name the host contract's storage.** HashLib.isLeaf's loop needs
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
