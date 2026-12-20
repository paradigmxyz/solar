// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {UtilsLib} from "../src/libraries/UtilsLib.sol";

/// Non-vacuity of CollateralBitmapHarness (alt/liq-bitmap.spec, --only <contract>.supplyCollateral;
/// not in targets.txt): each invariant tightened by one must fail.
/// Activated means holding at least 2 units (supplying 1 unit to an empty collateral breaks it).
/// @custom:spec-import ./LiqSpec.sol
/// @custom:broadcast-use LiqSpec.bitOfZeroAll
/// @custom:invariant cbIdx < 128 ==> (position[cbId][cbUser].collateral[cbIdx] > 1 <==> LiqSpec.bitOf(position[cbId][cbUser].collateralBitmap, cbIdx))
contract CollateralBitmapWrong is Midnight {}

/// At most 15 activated collaterals (supplyCollateral allows a 16th).
/// @custom:invariant UtilsLib.countBits(position[cbId][cbUser].collateralBitmap) <= 15
contract CollateralCountWrong is Midnight {}
