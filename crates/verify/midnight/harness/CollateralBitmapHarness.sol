// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {MAX_COLLATERALS_PER_BORROWER} from "../src/libraries/ConstantsLib.sol";

/// Port of certora/specs/CollateralBitmap.spec's strong invariant nonZeroCollateralsAreActivated:
/// a collateral bit is set exactly when the position holds that collateral (LiqSpec.bitOf is
/// Certora's getBit, b & (1 << k) != 0). Checked for every Midnight function (inherited and
/// verified as this contract's own) at entry, exit and before every external call, multicall
/// included, with no loop bound.
/// The position and index are (cbId, cbUser, cbIdx), ghosts of Midnight (specs/CollateralBitmap.spec)
/// that nothing writes, so they are arbitrary at entry and after every external call (which
/// havocs all state): the proof holds for every position and index without a quantifier over
/// storage. After the constructor every position is zero, where the invariant holds at every
/// index (the constructor check itself is made at the ghosts' deployment value).
/// @custom:spec-import ./LiqSpec.sol
/// @custom:broadcast-use LiqSpec.bitOfZeroAll
/// @custom:invariant cbIdx < 128 ==> (position[cbId][cbUser].collateral[cbIdx] != 0 <==> LiqSpec.bitOf(position[cbId][cbUser].collateralBitmap, cbIdx))
contract CollateralBitmapHarness is Midnight {}

/// CollateralBitmap.spec's strong invariant atMostMaxCollateralsBitsSet: a position never has more
/// than MAX_COLLATERALS_PER_BORROWER (16) activated collaterals. supplyCollateral checks the count
/// after setting a bit; withdrawCollateral and liquidate only clear bits, which never raises the
/// count (CollateralBitmapLemmas.clearBitCountLe, applied by specs/CollateralBitmap.spec).
/// Same ghost-position scheme as above.
/// @custom:invariant UtilsLib.countBits(position[cbId][cbUser].collateralBitmap) <= MAX_COLLATERALS_PER_BORROWER
contract CollateralCountHarness is Midnight {}
