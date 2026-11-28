# solar-verify gaps found by the Midnight port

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
