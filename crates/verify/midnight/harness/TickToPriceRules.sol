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

    /// E(r) = 1 + r + r^2 / 2 + r^3 / 6 (WAD-scaled), the series wExp evaluates at r = rOf(x).
    function eOf(int256 r) internal pure returns (int256) {
        return 1000000000000000000 + r + r * r / 2000000000000000000
            + r * r / 2000000000000000000 * r / 3000000000000000000;
    }

    /// wExp on the non-negative range, as its contract (specs/Math.spec) states it.
    function wPosBody(int256 x) internal pure returns (uint256) {
        return uint256(expROf(x)) * 2 ** uint256(qOf(x));
    }

    /// wExp, as its contract states it: the negative branch names -x as int256(0 - x), the form
    /// the unchecked negation in wExp's code takes.
    function wCode(int256 x) internal pure returns (uint256) {
        return x >= 0 ? wPosBody(x) : 1000000000000000000000000000000000000 / wPosBody(int256(0 - x));
    }

    /// @custom:opaque uninterpreted in specs, unfolded by reveal
    function wPos(int256 x) internal pure returns (uint256) {
        return uint256(expROf(x)) * 2 ** uint256(qOf(x));
    }

    /// @custom:opaque uninterpreted in specs, unfolded by reveal
    function wOf(int256 x) internal pure returns (uint256) {
        return x >= 0 ? wPos(x) : 1000000000000000000000000000000000000 / wPos(-x);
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
        /// @custom:use wLink(input)
        /// @custom:use wLink(M)
        /// @custom:use wMono(input, M)
        uint256 w = TickLib.wExp(input);
        /// @custom:assert w <= 20134595243400876315901952
    }

    /// @custom:requires -M <= x && x < 0
    function wExpIsMonotonicOnNegativeRange(int256 x) internal pure {
        int256 x1 = x + 1;
        /// @custom:use wLink(x)
        /// @custom:use wLink(x1)
        /// @custom:use wStep(x)
        uint256 w0 = TickLib.wExp(x);
        uint256 w1 = TickLib.wExp(x1);
        /// @custom:assert w0 == wOf(x)
        /// @custom:assert w1 == wOf(x1)
        /// @custom:assert w0 <= w1
    }

    /// @custom:requires 0 <= x && x < M
    /// @custom:requires qOf(x) == qOf(x + 1)
    /// @custom:ensures expROf(x) <= expROf(x + 1)
    function expRIsMonotonicWithinSegment(int256 x) internal pure {
        /// @custom:assert rOf(x + 1) == rOf(x) + 1
        /// @custom:use expRCore(rOf(x))
        x;
    }

    /// @custom:requires 0 <= x && x < M
    /// @custom:ensures qOf(x + 1) - qOf(x) == 0 || qOf(x + 1) - qOf(x) == 1
    function qIncreasesByZeroOrOne(int256 x) internal pure {}

    /// Certora's rule also assumes expR(x) <= expR(x + 1); here expRIsMonotonicWithinSegment proves it.
    /// @custom:requires 0 <= x && x < M
    /// @custom:requires qOf(x) == qOf(x + 1)
    function wExpIsMonotonicOnPositiveRangeWhenQStays(int256 x) internal pure {
        int256 x1 = x + 1;
        /// @custom:use wLink(x)
        /// @custom:use wLink(x1)
        /// @custom:use wPosStepStays(x)
        /// @custom:reveal wOf(x)
        /// @custom:reveal wOf(x1)
        uint256 w0 = TickLib.wExp(x);
        uint256 w1 = TickLib.wExp(x1);
        /// @custom:assert w0 == wOf(x)
        /// @custom:assert w1 == wOf(x1)
        /// @custom:assert w0 <= w1
    }

    /// @custom:requires 0 <= x && x < M
    /// @custom:requires qOf(x + 1) == qOf(x) + 1
    function wExpIsMonotonicOnPositiveRangeWhenQJumps(int256 x) internal pure {
        int256 x1 = x + 1;
        /// @custom:use wLink(x)
        /// @custom:use wLink(x1)
        /// @custom:use wPosStepJumps(x)
        /// @custom:reveal wOf(x)
        /// @custom:reveal wOf(x1)
        uint256 w0 = TickLib.wExp(x);
        uint256 w1 = TickLib.wExp(x1);
        /// @custom:assert w0 == wOf(x)
        /// @custom:assert w1 == wOf(x1)
        /// @custom:assert w0 <= w1
    }

    // ------------------------------------------------------------ lemmas: wExp is non-decreasing

    /// @custom:requires a <= b
    /// @custom:ensures a * c <= b * c
    function mulMonoU(uint256 a, uint256 b, uint256 c) internal pure {}

    /// @custom:requires 0 < a && a <= b
    /// @custom:ensures n / b <= n / a
    function divMonoU(uint256 n, uint256 a, uint256 b) internal pure {}

    /// The series is non-decreasing from r to r + 1 on wExp's reduced range.
    /// @custom:requires -322611214989459870 <= r && r < 370535965570485438
    /// @custom:ensures eOf(r) <= eOf(r + 1)
    function expRCore(int256 r) internal pure {
        if (r >= 0) {
            /// @custom:assert (r + 1) * (r + 1) >= r * r
            /// @custom:assert (r + 1) * (r + 1) / 2000000000000000000 >= r * r / 2000000000000000000
            /// @custom:assert (r + 1) * (r + 1) / 2000000000000000000 * (r + 1) >= r * r / 2000000000000000000 * r
            r;
        } else {
            /// @custom:assert (r + 1) * (r + 1) == r * r + 2 * r + 1
            /// @custom:assert r * r / 2000000000000000000 - (r + 1) * (r + 1) / 2000000000000000000 <= 1
            /// @custom:assert (r + 1) * (r + 1) / 2000000000000000000 <= r * r / 2000000000000000000
            /// @custom:assert (r + 1) * (r + 1) / 2000000000000000000 * r >= r * r / 2000000000000000000 * r
            /// @custom:assert (r + 1) * (r + 1) / 2000000000000000000 * (r + 1) >= r * r / 2000000000000000000 * r
            r;
        }
    }

    /// Bounds of the reduced argument and of the result on [0, 1e20].
    /// @custom:requires 0 <= x && x <= 100000000000000000000
    /// @custom:ensures 0 <= qOf(x) && qOf(x) <= 145
    /// @custom:ensures -322611214989459870 <= rOf(x) && rOf(x) < 370535965570485439
    /// @custom:ensures 500000000000000000 <= expROf(x) && expROf(x) <= 2000000000000000000
    /// @custom:ensures 500000000000000000 <= wPosBody(x) && wPosBody(x) <= 2 ** 206
    function wPosRange(int256 x) internal pure {
        /// @custom:assert 0 <= qOf(x) && qOf(x) <= 145
        /// @custom:assert -322611214989459870 <= rOf(x) && rOf(x) < 370535965570485439
        /// @custom:assert 0 <= sOf(x) && sOf(x) <= 70000000000000000
        /// @custom:assert -10000000000000000 <= tOf(x) && tOf(x) <= 10000000000000000
        /// @custom:assert 500000000000000000 <= expROf(x) && expROf(x) <= 2000000000000000000
        /// @custom:assert 1 <= 2 ** uint256(qOf(x)) && 2 ** uint256(qOf(x)) <= 2 ** 145
        /// @custom:use mulMonoU(uint256(expROf(x)), 2000000000000000000, 2 ** uint256(qOf(x)))
        /// @custom:use mulMonoU(500000000000000000, uint256(expROf(x)), 2 ** uint256(qOf(x)))
        x;
    }

    /// wOf is wExp as its contract states it.
    /// @custom:requires -M <= x && x <= M
    /// @custom:ensures wOf(x) == wCode(x)
    function wLink(int256 x) internal pure {
        /// @custom:reveal wOf(x)
        x;
        if (x >= 0) {
            /// @custom:use wPosRange(x)
            /// @custom:reveal wPos(x)
            x;
        } else {
            /// @custom:use wPosRange(int256(0 - x))
            /// @custom:use wPosRange(-x)
            /// @custom:reveal wPos(int256(0 - x))
            /// @custom:reveal wPos(-x)
            x;
        }
    }

    /// @custom:requires 0 <= x && x < M
    /// @custom:requires qOf(x) == qOf(x + 1)
    /// @custom:ensures wPos(x) <= wPos(x + 1)
    function wPosStepStays(int256 x) internal pure {
        /// @custom:use wPosRange(x)
        /// @custom:use wPosRange(x + 1)
        /// @custom:use expRIsMonotonicWithinSegment(x)
        /// @custom:use mulMonoU(uint256(expROf(x)), uint256(expROf(x + 1)), 2 ** uint256(qOf(x)))
        /// @custom:reveal wPos(x)
        /// @custom:reveal wPos(x + 1)
        x;
    }

    /// @custom:requires 0 <= x && x < M
    /// @custom:requires qOf(x + 1) == qOf(x) + 1
    /// @custom:ensures wPos(x) <= wPos(x + 1)
    function wPosStepJumps(int256 x) internal pure {
        /// @custom:use wPosRange(x)
        /// @custom:use wPosRange(x + 1)
        /// @custom:reveal wPos(x)
        /// @custom:reveal wPos(x + 1)
        x;
    }

    /// @custom:requires 0 <= x && x < M
    /// @custom:ensures 0 < wPos(x) && wPos(x) <= wPos(x + 1)
    function wPosStep(int256 x) internal pure {
        /// @custom:use qIncreasesByZeroOrOne(x)
        /// @custom:use wPosRange(x)
        /// @custom:reveal wPos(x)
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
        /// @custom:reveal wOf(x)
        /// @custom:reveal wOf(x + 1)
        x;
        if (x >= 0) {
            /// @custom:use wPosStep(x)
            x;
        } else {
            /// @custom:use wPosStep(-x - 1)
            /// @custom:use divMonoU(1000000000000000000000000000000000000, wPos(-x - 1), wPos(-x))
            /// @custom:use wPosRange(0)
            /// @custom:reveal wPos(0)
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
