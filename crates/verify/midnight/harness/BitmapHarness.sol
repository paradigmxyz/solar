// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";

/// UtilsLib.countBits's four SWAR stages, written as in its body.
library Pop {
    function s1(uint128 x) internal pure returns (uint128) {
        unchecked {
            x = x - ((x >> 1) & 0x55555555555555555555555555555555);
            return x;
        }
    }

    function s2(uint128 x) internal pure returns (uint128) {
        unchecked {
            x = (x & 0x33333333333333333333333333333333) + ((x >> 2) & 0x33333333333333333333333333333333);
            return x;
        }
    }

    function s3(uint128 x) internal pure returns (uint128) {
        unchecked {
            x = (x + (x >> 4)) & 0x0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f;
            return x;
        }
    }

    function s4(uint128 x) internal pure returns (uint256) {
        unchecked {
            return (x * 0x01010101010101010101010101010101) >> 120;
        }
    }
}

/// The popcount lemmas the count rules rest on, each proved on its own: countBits is the
/// composition of its stages, and setting a clear bit adds one to the 2-bit field, then the
/// nibble, then the byte that holds it, and one to the final sum. Each stage keeps its fields
/// small enough that the next one does not carry.
library PopLemmas {
    /// @custom:ensures result == UtilsLib.countBits(x) && result == Pop.s4(Pop.s3(Pop.s2(Pop.s1(x))))
    function compose(uint128 x) internal pure returns (uint256 result) {
        result = UtilsLib.countBits(x);
        Pop.s4(Pop.s3(Pop.s2(Pop.s1(x))));
    }

    /// @custom:requires k < 128 && (x >> k) % 2 == 0
    /// @custom:ensures Pop.s1(x | uint128(1 << k)) == Pop.s1(x) + (1 << (2 * (k / 2)))
    /// @custom:ensures ((Pop.s1(x) >> (2 * (k / 2))) & 3) <= 1
    /// @custom:ensures (Pop.s1(x) & (Pop.s1(x) >> 1) & 0x55555555555555555555555555555555) == 0
    function l1(uint128 x, uint256 k) internal pure {
        Pop.s1(x | uint128(1 << k));
        Pop.s1(x);
    }

    /// @custom:requires j < 64
    /// @custom:requires (y & (y >> 1) & 0x55555555555555555555555555555555) == 0
    /// @custom:requires ((y >> (2 * j)) & 3) <= 1
    /// @custom:ensures Pop.s2(y + (1 << (2 * j))) == Pop.s2(y) + (1 << (4 * (j / 2)))
    /// @custom:ensures ((Pop.s2(y) >> (4 * (j / 2))) & 15) <= 3
    /// @custom:ensures (Pop.s2(y) & 0x88888888888888888888888888888888) == 0
    /// @custom:ensures ((Pop.s2(y) >> 2) & (Pop.s2(y) | (Pop.s2(y) >> 1)) & 0x11111111111111111111111111111111) == 0
    function l2(uint128 y, uint256 j) internal pure {
        unchecked {
            Pop.s2(y + uint128(1 << (2 * j)));
        }
        Pop.s2(y);
    }

    /// @custom:requires m < 32
    /// @custom:requires (z & 0x88888888888888888888888888888888) == 0
    /// @custom:requires ((z >> 2) & (z | (z >> 1)) & 0x11111111111111111111111111111111) == 0
    /// @custom:requires ((z >> (4 * m)) & 15) <= 3
    /// @custom:ensures Pop.s3(z + (1 << (4 * m))) == Pop.s3(z) + (1 << (8 * (m / 2)))
    /// @custom:ensures ((Pop.s3(z) >> (8 * (m / 2))) & 255) <= 7
    /// @custom:ensures (Pop.s3(z) & 0xf0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0) == 0
    /// @custom:ensures ((Pop.s3(z) >> 3) & (Pop.s3(z) | (Pop.s3(z) >> 1) | (Pop.s3(z) >> 2)) & 0x01010101010101010101010101010101) == 0
    function l3(uint128 z, uint256 m) internal pure {
        unchecked {
            Pop.s3(z + uint128(1 << (4 * m)));
        }
        Pop.s3(z);
    }

    /// @custom:requires p < 16
    /// @custom:requires (w & 0xf0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0) == 0
    /// @custom:requires ((w >> 3) & (w | (w >> 1) | (w >> 2)) & 0x01010101010101010101010101010101) == 0
    /// @custom:requires ((w >> (8 * p)) & 255) <= 7
    /// @custom:ensures Pop.s4(w + (1 << (8 * p))) == Pop.s4(w) + 1
    function l4(uint128 w, uint256 p) internal pure {
        unchecked {
            Pop.s4(w + uint128(1 << (8 * p)));
        }
        Pop.s4(w);
    }

    /// Setting clear bit k of x adds one to its count.
    /// @custom:requires k < 128 && (x >> k) % 2 == 0
    /// @custom:ensures UtilsLib.countBits(x | uint128(1 << k)) == UtilsLib.countBits(x) + 1
    function addBit(uint128 x, uint256 k) internal pure {
        uint128 x2 = x | uint128(1 << k);
        uint256 c1 = compose(x);
        uint256 c2 = compose(x2);
        l1(x, k);
        uint128 y = Pop.s1(x);
        l2(y, k / 2);
        uint128 z = Pop.s2(y);
        l3(z, k / 4);
        uint128 w = Pop.s3(z);
        l4(w, k / 8);
        /// @custom:assert Pop.s1(x2) == y + (1 << (2 * (k / 2)))
        /// @custom:assert Pop.s2(Pop.s1(x2)) == z + (1 << (4 * (k / 4)))
        /// @custom:assert Pop.s3(Pop.s2(Pop.s1(x2))) == w + (1 << (8 * (k / 8)))
        /// @custom:assert c2 == c1 + 1
        c1;
    }
}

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
        if (!wasSet) PopLemmas.addBit(bitmap, bit);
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
        if (wasSet) PopLemmas.addBit(bitmapAfter, bit);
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
