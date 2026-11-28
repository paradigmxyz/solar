# Certora to solar-verify port

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|

## Health and liquidation (area: liq)

Certora confs: loop_iter 2 to 5 with optimistic_loop and optimistic_hashing, mulDiv and maxLif
summarized by ghosts with axioms assumed (MulDivAxioms.spec), the oracle price constant per
oracle, multicall removed, callbacks non-reentrant (HAVOC_ECF) except Healthiness (havoc with
assumed health). Here: loops unbounded, mulDiv is UtilsLib's own code (opaque with an exact
contract, specs/Math.spec) and each axiom used is a proved broadcast lemma
(harness/MulDivLemmas.sol, harness/LiqLemmas.sol), maxLif is the real function, multicall and
reentrancy kept. Target: harness/Liq.sol (MidnightLiq: Midnight plus the lemmas; MidnightNoDebt:
plus the NoDebtWithoutCollateral invariant).

"Frame form": an assert at the function's first non-view external call, where all of its own
storage writes are done (Midnight writes before calling out), comparing against old(), the state
on entry. It states the function's own effect at any reentrancy depth; Certora instead models the
callbacks as non-reentrant.

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| LiquidationProfitability | liquidationLifRepaidUnits | ported, changed form | specs/LiquidationProfitability.spec | Asserts in liquidate once both amounts are computed. Price: the one liquidate read for collateralIndex (Certora: a per-oracle ghost); maxLif >= WAD proved (LiqLemmas.wadSquaredOverAtMostWad), not assumed. |
| LiquidationProfitability | liquidationLifSeizedAssets | ported, changed form | same | As above. |
| LiquidationBoundedByLIF | liquidationProfitBoundedInputRepaidUnits | ported, changed form | specs/LiquidationBoundedByLIF.spec | Same point and price; no data.length == 0 restriction (Certora's, for performance). |
| LiquidationBoundedByLIF | liquidationProfitBoundedSeizedAssets | ported, changed form | same | Certora needs nonZeroCollateralsAreActivated because its price is the oracle's even for a non-activated collateral; with the price liquidate read (0 then) the bound needs no invariant. |
| LiquidationBoundedByLIF | nonZeroCollateralsAreActivated (requireInvariant) | not needed | - | Proved in CollateralBitmap.spec; nothing here rests on it. |
| Liquidate | liquidateOnlyAffectsBalancesWhenLiquidatable | ported, frame form; weakened in one conjunct | specs/Liquidate.spec | Credit unchanged; debt, collateral and bitmap change only for (id, borrower[, collateralIndex]), debt and collateral only down; debt > 0 and unlocked on entry. 'Liquidatable' is 'matured, or debt > maxDebt' with maxDebt liquidate's own loop over the bitmap; Certora's '!isHealthy' (the same loop in isHealthy) needs a spec-level sum over the bitmap (GAPS). |
| Healthiness | notLiquidatableWhenLocked | ported | specs/Liquidate.spec | liquidate returns only if the borrower was unlocked on entry. |
| Healthiness | stayHealthyLiquidateOtherBorrower | ported, frame form | specs/Liquidate.spec | Another position's debt, bitmap, collateral and lock are unchanged by liquidate, so with fixed prices its health is unchanged (health is a function of exactly these). |
| Healthiness | stayHealthyLiquidateSameBorrower | not ported | GAPS: bitmap sums | Health after seizing is a sum over the bitmap with one term lowered. |
| Healthiness | stayHealthyOrLocked | not ported | GAPS: bitmap sums | supplyCollateral needs the sum to be monotone in one collateral (the other functions only lower debt, re-check health, or leave the position alone). |
| Healthiness | liquidationLockedPreserved | not ported | GAPS: two-state across calls | |
| Healthiness | notLiquidationLocked | not ported | GAPS: two-state across calls | |
| MaxRepaidHealthy | liquidateAtCapRestoresHealth | not ported | GAPS: bitmap sums | |
| NoDebtWithoutCollateral | lockedOrNoDebtWithoutCollateral | ported | harness/Liq.sol (MidnightNoDebt invariant), specs/NoDebtWithoutCollateral.spec (liquidate loop invariant) | Contract invariant: holds on entry and exit of every function and before every external call (strong invariant; havoc at calls as with -havocAllByDefault). |
| NoDebtWithoutCollateral(NativeECF) | liquidationLockClearedAtBoundary | not ported | GAPS: two-state across calls | |
| NoDebtWithoutCollateral(NativeECF) | liquidationLockNeutral | not ported | GAPS: two-state across calls | liquidate's own part is in specs/Liquidate.spec (no lock write before its callbacks). |
| RealizableBadDebt | realizableBadDebtCannotIncrease | not ported | GAPS: bitmap sums | |
| RealizableBadDebt | liquidateRealizesTotalUnits | ported, changed form | specs/Liquidate.spec | totalUnits drops by exactly liquidate's badDebt (Certora's realizableBadDebt wrapper is a verbatim copy of that loop), and badDebt <= debt. Certora's 'badDebt <= totalUnits' follows under its precondition debt <= totalUnits. |
| RealizableBadDebt | healthyHasNoRealizableBadDebt | not ported | GAPS: bitmap sums | Relates isHealthy's loop to the bad-debt loop. |
| RealizableBadDebtLiquidate | liquidateRealizesBadDebt | not ported | GAPS: bitmap sums | |
| RealizableBadDebtLiquidate | liquidateDoesNotIncreaseOtherRealizableBadDebt | ported, frame form | specs/Liquidate.spec | Another position's debt, bitmap and collateral are unchanged by liquidate; its realizable bad debt is a function of these and the fixed prices. |
| PostDropRealizableBadDebt | postDropRbdLiquidateNonIncrease | not ported | GAPS: bitmap sums | |
