// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {PopLemmas} from "./BitmapHarness.sol";

/// Lemmas of CollateralBitmap.spec's invariants (specs/CollateralBitmap.spec applies them at
/// Midnight's clearBit sites), proved from PopLemmas.addBit.
library CollateralBitmapLemmas {
    /// Clearing a bit never raises the count, for any bit index: clearing a set bit k < 128 lowers
    /// it by one (PopLemmas.addBit applied to the cleared bitmap), and otherwise clearBit leaves the
    /// bitmap unchanged (bit k clear, or k >= 128 where ~(1 << k) keeps the low 128 bits). Stated
    /// for y the cleared bitmap, with no requires (a use after a write only some paths make).
    /// @custom:ensures y == UtilsLib.clearBit(x, k) ==> UtilsLib.countBits(y) <= UtilsLib.countBits(x)
    function clearBitCountLe(uint128 x, uint128 y, uint256 k) internal pure {
        if (y != UtilsLib.clearBit(x, k)) return;
        if (k < 128 && (x >> k) % 2 == 1) {
            /// @custom:assert (y >> k) % 2 == 0 && (y | uint128(1 << k)) == x
            PopLemmas.addBit(y, k);
        } else {
            /// @custom:assert y == x
            return;
        }
    }
}
