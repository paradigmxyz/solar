// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {LiqLemmas} from "./LiqLemmas.sol";

/// Healthiness.liquidationLockedPreserved and NoDebtWithoutCollateral(NativeECF).liquidationLockNeutral:
/// every entry point leaves the liquidation lock of a position as it found it, assuming the
/// external calls it makes do (Certora's induction: reentrant calls run entry points, which keep
/// it). The position is (LiqSpec.trackedId(), LiqSpec.trackedUser()), uninterpreted constants, so
/// this holds for every position. It also gives Healthiness.notLiquidationLocked and
/// liquidationLockClearedAtBoundary: a lock clear before a call is clear after it.
/// Run with alt/liq-lock.spec (the mulDiv contracts only) or in the shared tree.
/// @custom:spec-import ./LiqSpec.sol
/// @custom:broadcast-use LiqLemmas.LiqMulDiv
/// @custom:call-stable liquidationLocked(LiqSpec.trackedId(), LiqSpec.trackedUser()) == old(liquidationLocked(LiqSpec.trackedId(), LiqSpec.trackedUser()))
contract MidnightLock is Midnight {}
