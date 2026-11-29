// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";
import {LiqLemmas} from "./LiqLemmas.sol";

/// Non-vacuity of MidnightNoDebt (alt/liq-nodebt.spec, --only MidnightNoDebtWrong.take; not in
/// targets.txt): without the liquidation-lock exception the invariant fails in take, whose seller
/// may hold debt without collateral during the callbacks.
/// @custom:ghost bytes32 ndwId
/// @custom:ghost address ndwUser
/// @custom:invariant position[ndwId][ndwUser].collateralBitmap == 0 ==> position[ndwId][ndwUser].debt == 0
/// @custom:broadcast-use LiqLemmas.LiqMulDiv MulDivLemmas.axiomMathMulDivUpMonotoneA MulDivLemmas.axiomMathMulDivUpMonotoneD MulDivLemmas.axiomMathMulDivInverseUpDown
contract MidnightNoDebtWrong is Midnight {}
