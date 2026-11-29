// SPDX-License-Identifier: MIT
// Bit lemmas for the calls-area alt trees, over UtilsLib's own clearBit (opaque
// with its exact contract in the trees that use them).
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";

library CallsBitLemmas {
    /// clearBit(b, i) keeps every bit k of b but i, and clears bit i.
    /// @custom:requires bit < 128
    /// @custom:ensures k < 128 ==> (((UtilsLib.clearBit(bitmap, bit) & (1 << k)) != 0) == (((bitmap & (1 << k)) != 0) && k != bit))
    function clearBitKeeps(uint128 bitmap, uint256 bit, uint256 k) internal pure {
        /// @custom:reveal UtilsLib.clearBit(bitmap, bit)
        return;
    }
}
