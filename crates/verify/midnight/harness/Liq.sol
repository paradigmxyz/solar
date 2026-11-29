// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";
import {LiqLemmas} from "./LiqLemmas.sol";

/// Midnight with the liq area's lemmas in scope: verifies Midnight's functions (inherited, as its
/// own) against every spec, with the mulDiv lemmas the liquidation specs rest on.
/// @custom:broadcast-use LiqLemmas.LiqMulDiv
contract MidnightLiq is Midnight {}

/// NoDebtWithoutCollateral.spec's lockedOrNoDebtWithoutCollateral: a position with an empty
/// collateral bitmap has no debt, unless it is under the liquidation lock (a seller during take's
/// callbacks). In liquidate, seizing a last collateral repays at least the debt left after the bad
/// debt is realized: MonotoneD and InverseUpDown of mulDivUp/mulDivDown (Certora's preserved block).
/// The position is (liqFrameId, liqFrameUser): ghosts that nothing writes, arbitrary on entry and
/// after every external call (where all state is havocked), so proving the invariant for them proves
/// it for every position; the quantified form (forall over keccak-addressed transient locks) is
/// unknown at 70 s even in multicall.
/// @custom:invariant liquidationLocked(liqFrameId, liqFrameUser) || (position[liqFrameId][liqFrameUser].collateralBitmap == 0 ==> position[liqFrameId][liqFrameUser].debt == 0)
/// @custom:broadcast-use LiqLemmas.LiqMulDiv MulDivLemmas.axiomMathMulDivUpMonotoneA MulDivLemmas.axiomMathMulDivUpMonotoneD MulDivLemmas.axiomMathMulDivInverseUpDown
contract MidnightNoDebt is Midnight {}

/// Healthiness.liquidationLockedPreserved and NoDebtWithoutCollateral(NativeECF).liquidationLockNeutral:
/// every entry point leaves the liquidation lock of a position as it found it, assuming the
/// external calls it makes do (Certora's induction: reentrant calls run entry points, which keep
/// it). The position is (LiqSpec.trackedId(), LiqSpec.trackedUser()), uninterpreted constants, so
/// this holds for every position. It also gives Healthiness.notLiquidationLocked and
/// liquidationLockClearedAtBoundary: a lock clear before a call is clear after it.
/// @custom:spec-import ./LiqSpec.sol
/// @custom:broadcast-use LiqLemmas.LiqMulDiv
/// @custom:call-stable liquidationLocked(LiqSpec.trackedId(), LiqSpec.trackedUser()) == old(liquidationLocked(LiqSpec.trackedId(), LiqSpec.trackedUser()))
contract MidnightLock is Midnight {}
