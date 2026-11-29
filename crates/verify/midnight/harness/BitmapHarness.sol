// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";

/// Port of certora/specs/Bitmap.spec (run against certora/helpers/Utils.sol there): each Certora
/// rule is a function whose requires are the rule's requires and whose ensures are its
/// asserts, over UtilsLib's own setBit, clearBit, msb and countBits (inlined, not summarized).
contract BitmapHarness {
    /// Utils.getBit of the Certora helper.
    function isSet(uint128 bitmap, uint256 bit) public pure returns (bool) {
        return bitmap & (1 << bit) != 0;
    }

    /// @custom:ensures !isBitSet
    /// @custom:ensures count == 0
    function zeroBitmapEmpty(uint256 bit) public pure returns (bool isBitSet, uint256 count) {
        isBitSet = isSet(0, bit);
        count = UtilsLib.countBits(0);
    }

    /// @custom:ensures bit >= 128 ==> !isBitSet
    function getBitmapOutOfRange(uint128 bitmap, uint256 bit) public pure returns (bool isBitSet) {
        isBitSet = isSet(bitmap, bit);
    }

    /// @custom:requires bit < 128 && otherBit < 128
    /// @custom:ensures bitAfter
    /// @custom:ensures otherBit != bit ==> otherBefore == otherAfter
    /// @custom:ensures countAfter == countBefore + (wasSet ? 0 : 1)
    function setBitSetsBit(uint128 bitmap, uint256 bit, uint256 otherBit)
        public
        pure
        returns (bool bitAfter, bool otherBefore, bool otherAfter, bool wasSet, uint256 countBefore, uint256 countAfter)
    {
        otherBefore = isSet(bitmap, otherBit);
        wasSet = isSet(bitmap, bit);
        countBefore = UtilsLib.countBits(bitmap);
        uint128 bitmapAfter = UtilsLib.setBit(bitmap, bit);
        otherAfter = isSet(bitmapAfter, otherBit);
        bitAfter = isSet(bitmapAfter, bit);
        countAfter = UtilsLib.countBits(bitmapAfter);
    }

    /// @custom:requires bit < 128 && otherBit < 128
    /// @custom:ensures !bitAfter
    /// @custom:ensures otherBit != bit ==> otherBefore == otherAfter
    /// @custom:ensures countAfter == countBefore - (wasSet ? 1 : 0)
    function clearBitClearsBit(uint128 bitmap, uint256 bit, uint256 otherBit)
        public
        pure
        returns (bool bitAfter, bool otherBefore, bool otherAfter, bool wasSet, uint256 countBefore, uint256 countAfter)
    {
        otherBefore = isSet(bitmap, otherBit);
        wasSet = isSet(bitmap, bit);
        countBefore = UtilsLib.countBits(bitmap);
        uint128 bitmapAfter = UtilsLib.clearBit(bitmap, bit);
        otherAfter = isSet(bitmapAfter, otherBit);
        bitAfter = isSet(bitmapAfter, bit);
        countAfter = UtilsLib.countBits(bitmapAfter);
    }

    /// @custom:ensures count <= 128
    function countBitsAtMost128(uint128 bitmap) public pure returns (uint256 count) {
        count = UtilsLib.countBits(bitmap);
    }

    /// @custom:ensures count > 0
    function countBitsPositiveWhenBitSet(uint128 bitmap, uint256 bit) public pure returns (uint256 count) {
        require(isSet(bitmap, bit));
        count = UtilsLib.countBits(bitmap);
    }

    /// @custom:ensures bitmap == 0 ==> msbBit == 2 ** 256 - 1
    /// @custom:ensures bitmap != 0 ==> msbBit < 128
    /// @custom:ensures bitmap != 0 ==> msbSet
    /// @custom:ensures bitmap != 0 && otherSet ==> otherBit <= msbBit
    function msbReturnsLargestSetBit(uint128 bitmap, uint256 otherBit)
        public
        pure
        returns (uint256 msbBit, bool msbSet, bool otherSet)
    {
        msbBit = UtilsLib.msb(bitmap);
        msbSet = isSet(bitmap, msbBit);
        otherSet = isSet(bitmap, otherBit);
    }
}
