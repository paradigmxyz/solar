// SPDX-License-Identifier: MIT
// Bit lemmas for the calls-area alt trees, over UtilsLib's own clearBit (opaque
// with its exact contract in the trees that use them) and bitOf, Certora's getBit
// (opaque, so the loops' steps are propositional).
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";

library CallsBitLemmas {
    /// Bit k of b is set (Certora's Utils.getBit).
    /// @custom:opaque
    function bitOf(uint256 b, uint256 k) internal pure returns (bool) {
        return b & (1 << k) != 0;
    }

    /// clearBit(b, i) keeps every bit k of b but i, and clears bit i.
    /// @custom:requires bit < 128
    /// @custom:ensures k < 128 ==> (bitOf(UtilsLib.clearBit(bitmap, bit), k) == (bitOf(bitmap, k) && k != bit))
    function clearBitKeeps(uint128 bitmap, uint256 bit, uint256 k) internal pure {
        /// @custom:reveal UtilsLib.clearBit(bitmap, bit)
        /// @custom:reveal bitOf(UtilsLib.clearBit(bitmap, bit), k)
        /// @custom:reveal bitOf(bitmap, k)
        return;
    }

    /// The zero bitmap has no bit set.
    /// @custom:ensures !bitOf(0, k)
    function bitOfZero(uint256 k) internal pure {
        /// @custom:reveal bitOf(0, k)
        return;
    }
}
