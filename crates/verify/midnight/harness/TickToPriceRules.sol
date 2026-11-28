// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {TickLib, MAX_TICK, LN_ONE_PLUS_DELTA, PRICE_ROUNDING_STEP} from "../src/libraries/TickLib.sol";

/// Certora's TickToPrice.spec (helpers/TickLibWrapper.sol), one function per rule, with the
/// lemmas that replace the rules' "require ..., see rule X" steps by proofs.
///
/// TickLib.wExp has an exact contract (specs/Math.spec): on |x| <= 1e20 it returns wOf(x)
/// below. qOf, rOf, sOf, tOf and expROf are Certora's qOnPositiveRange and expR, in unbounded
/// spec arithmetic with Solidity's rounding towards zero.
contract TickToPriceRules {
    int256 internal constant M = 16817989975223754156;

    function qOf(int256 x) internal pure returns (int256) {
        return (x + 322611214989459870) / 693147180559945309;
    }

    function rOf(int256 x) internal pure returns (int256) {
        return x - qOf(x) * 693147180559945309;
    }

    function sOf(int256 x) internal pure returns (int256) {
        return rOf(x) * rOf(x) / 2000000000000000000;
    }

    function tOf(int256 x) internal pure returns (int256) {
        return sOf(x) * rOf(x) / 3000000000000000000;
    }

    function expROf(int256 x) internal pure returns (int256) {
        return 1000000000000000000 + rOf(x) + sOf(x) + tOf(x);
    }

    function wPos(int256 x) internal pure returns (uint256) {
        return uint256(expROf(x)) * 2 ** uint256(qOf(x));
    }

    function wOf(int256 x) internal pure returns (uint256) {
        return x >= 0 ? wPos(x) : 1000000000000000000000000000000000000 / wPos(int256(0 - x));
    }

    // ------------------------------------------------------------ wExp

    /// @custom:ensures qOf(x) >= 0
    /// @custom:ensures rOf(x) >= -322611214989459870 && rOf(x) < 693147180559945309 - 322611214989459870
    /// @custom:ensures rOf(x) < 693147180559945309 && rOf(x) > -693147180559945309
    /// @custom:ensures expROf(x) >= 0
    function wExpCasting(uint256 x) internal pure {}

    function cvlMaxInputIsMaxInput() internal pure {
        int256 m = LN_ONE_PLUS_DELTA * int256(MAX_TICK / 2);
        /// @custom:assert m == 16817989975223754156
    }

    function maxOutputIsWExpOfMaxInput() internal pure {
        uint256 w = TickLib.wExp(LN_ONE_PLUS_DELTA * int256(MAX_TICK / 2));
        /// @custom:assert w == 20134595243400876315901952
    }

    /// Certora's rule also assumes wExp(input) <= wExp(maxInput()); here wMono proves it.
    /// @custom:requires -M <= input && input <= M
    function wExpOutputBound(int256 input) internal pure {
        /// @custom:use wMono(input, M)
        uint256 w = TickLib.wExp(input);
        /// @custom:assert w <= 20134595243400876315901952
    }

    /// @custom:requires -M <= x && x < 0
    function wExpIsMonotonicOnNegativeRange(int256 x) internal pure {
        /// @custom:use wStep(x)
        uint256 w0 = TickLib.wExp(x);
        uint256 w1 = TickLib.wExp(x + 1);
        /// @custom:assert w0 <= w1
    }

    /// @custom:requires 0 <= x && x < M
    /// @custom:requires qOf(x) == qOf(x + 1)
    /// @custom:ensures expROf(x) <= expROf(x + 1)
    function expRIsMonotonicWithinSegment(int256 x) internal pure {}

    /// @custom:requires 0 <= x && x < M
    /// @custom:ensures qOf(x + 1) - qOf(x) == 0 || qOf(x + 1) - qOf(x) == 1
    function qIncreasesByZeroOrOne(int256 x) internal pure {}

    /// Certora's rule also assumes expR(x) <= expR(x + 1); here expRIsMonotonicWithinSegment proves it.
    /// @custom:requires 0 <= x && x < M
    /// @custom:requires qOf(x) == qOf(x + 1)
    function wExpIsMonotonicOnPositiveRangeWhenQStays(int256 x) internal pure {
        /// @custom:use wPosStepStays(x)
        uint256 w0 = TickLib.wExp(x);
        uint256 w1 = TickLib.wExp(x + 1);
        /// @custom:assert w0 <= w1
    }

    /// @custom:requires 0 <= x && x < M
    /// @custom:requires qOf(x + 1) == qOf(x) + 1
    function wExpIsMonotonicOnPositiveRangeWhenQJumps(int256 x) internal pure {
        /// @custom:use wPosStepJumps(x)
        uint256 w0 = TickLib.wExp(x);
        uint256 w1 = TickLib.wExp(x + 1);
        /// @custom:assert w0 <= w1
    }

    // ------------------------------------------------------------ lemmas: wExp is non-decreasing

    /// @custom:requires 0 <= x && x <= M
    /// @custom:ensures expROf(x) > 0
    function expRPositive(int256 x) internal pure {}

    /// @custom:requires 0 <= x && x < M
    /// @custom:requires qOf(x) == qOf(x + 1)
    /// @custom:ensures wPos(x) <= wPos(x + 1)
    function wPosStepStays(int256 x) internal pure {
        /// @custom:use expRIsMonotonicWithinSegment(x)
        x;
    }

    /// @custom:requires 0 <= x && x < M
    /// @custom:requires qOf(x + 1) == qOf(x) + 1
    /// @custom:ensures wPos(x) <= wPos(x + 1)
    function wPosStepJumps(int256 x) internal pure {}

    /// @custom:requires 0 <= x && x < M
    /// @custom:ensures 0 < wPos(x) && wPos(x) <= wPos(x + 1)
    function wPosStep(int256 x) internal pure {
        /// @custom:use qIncreasesByZeroOrOne(x)
        /// @custom:use expRPositive(x)
        x;
        if (qOf(x) == qOf(x + 1)) {
            /// @custom:use wPosStepStays(x)
            x;
        } else {
            /// @custom:use wPosStepJumps(x)
            x;
        }
    }

    /// @custom:requires -M <= x && x < M
    /// @custom:ensures wOf(x) <= wOf(x + 1)
    function wStep(int256 x) internal pure {
        if (x >= 0) {
            /// @custom:use wPosStep(x)
            x;
        } else {
            /// @custom:use wPosStep(-x - 1)
            x;
        }
    }

    /// wExp is non-decreasing on [-maxInput, maxInput], by induction on wStep.
    /// @custom:requires -M <= x && x <= y && y <= M
    /// @custom:ensures wOf(x) <= wOf(y)
    function wMono(int256 x, int256 y) internal pure {
        int256 i = x;
        /// @custom:invariant x <= i && i <= y && wOf(x) <= wOf(i)
        /// @custom:decreases y - i
        while (i < y) {
            /// @custom:use wStep(i)
            i = i + 1;
        }
    }

    // ------------------------------------------------------------ tickToPrice

    function cvlMaxTickIsMaxTick() internal pure {
        uint256 t = MAX_TICK;
        /// @custom:assert t == 6744
    }

    function tickToPriceIsZeroAtZero() internal pure {
        uint256 p = TickLib.tickToPrice(0);
        /// @custom:assert p == 0
    }

    function tickToPriceIsOneAtMaxTick() internal pure {
        uint256 p = TickLib.tickToPrice(MAX_TICK);
        /// @custom:assert p == 10 ** 18
    }

    function tickToPriceUsesPriceRoundingStep(uint256 tick) internal pure {
        uint256 p = TickLib.tickToPrice(tick);
        /// @custom:assert p % PRICE_ROUNDING_STEP == 0
    }

    function tickToPriceAtMostWad(uint256 tick) internal pure {
        uint256 p = TickLib.tickToPrice(tick);
        /// @custom:assert p <= 10 ** 18
    }
}
