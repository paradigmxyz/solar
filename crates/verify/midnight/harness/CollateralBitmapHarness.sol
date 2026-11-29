// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {UtilsLib} from "../src/libraries/UtilsLib.sol";

/// Port of certora/specs/CollateralBitmap.spec's strong invariant nonZeroCollateralsAreActivated:
/// a collateral bit is set exactly when the position holds that collateral. Checked for every
/// Midnight function (inherited and verified as this contract's own) at entry, exit and before
/// every external call, multicall included.
/// @custom:invariant forall bytes32 id, address u, uint256 i :: i < 128 ==> (position[id][u].collateral[i] != 0 <==> (position[id][u].collateralBitmap >> i) % 2 == 1)
contract CollateralBitmapHarness is Midnight {}
