# solar-verify gaps found by the Midnight port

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
