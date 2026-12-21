// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {TickLib, MAX_TICK, LN_ONE_PLUS_DELTA, PRICE_ROUNDING_STEP} from "../src/libraries/TickLib.sol";
import {TickPriceSpec} from "./TickPriceSpec.sol";

/// Certora's TickToPrice.spec (helpers/TickLibWrapper.sol), one function per rule, with the
/// lemmas that replace the rules' "require ..., see rule X" steps by proofs.
///
/// TickLib.wExp has an exact contract (specs/Math.spec): on |x| <= 1e20 it returns wOf(x)
/// below. qOf, rOf, sOf, tOf and expROf are Certora's qOnPositiveRange and expR, in unbounded
/// spec arithmetic with Solidity's rounding towards zero. A library, so that specs elsewhere
/// (TickLib.priceToTick's loop) can name its functions.
library TickToPriceRules {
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
        /// At a jump r goes from ln2 - offset - 1 to -offset, where expR halves exactly.
        /// @custom:assert rOf(x) == 370535965570485438 && rOf(x + 1) == -322611214989459870
        /// @custom:assert expROf(x) == 1447663323139670138 && expROf(x + 1) == 723831661569835069
        /// @custom:assert 2 ** uint256(qOf(x + 1)) == 2 * 2 ** uint256(qOf(x))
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

    // ------------------------------------------------------------ TickToPriceIsMonotonic.spec

    /// tickToPrice's argument to wExp, written as its unchecked code computes it.
    function argOf(uint256 tick) internal pure returns (int256) {
        return int256(4987541511039073 * int256(3372 - int256(tick)));
    }

    /// tickToPrice as a function of wExp's result w (w <= 2^206, so nothing wraps).
    function priceOfW(uint256 w) internal pure returns (uint256) {
        return ((1000000000000000000000000000000000000 + (1000000000000000000 + w - 1) / 2)
                / (1000000000000000000 + w) + (100000000000 - 1) / 2) / 100000000000 * 100000000000;
    }

    /// Rounding half down of n / d is non-increasing in d.
    /// @custom:requires 1 <= d1 && d1 <= d2 && n <= 2 ** 200 && d2 <= 2 ** 210
    /// @custom:ensures (n + (d2 - 1) / 2) / d2 <= (n + (d1 - 1) / 2) / d1
    function divHalfDownAntitone(uint256 n, uint256 d1, uint256 d2) internal pure {
        /// @custom:assert ((n + (d2 - 1) / 2) / d2) * d2 <= n + (d2 - 1) / 2
        /// @custom:assert (d2 - 1) / 2 - (d1 - 1) / 2 <= d2 - d1
        /// @custom:assert ((n + (d2 - 1) / 2) / d2) * d1 == ((n + (d2 - 1) / 2) / d2) * d2 - ((n + (d2 - 1) / 2) / d2) * (d2 - d1)
        /// @custom:assert ((n + (d2 - 1) / 2) / d2) >= 1 ==> ((n + (d2 - 1) / 2) / d2) * (d2 - d1) >= d2 - d1
        /// @custom:assert ((n + (d2 - 1) / 2) / d2) * d1 <= n + (d1 - 1) / 2
        n;
    }

    /// @custom:requires w2 <= w1 && w1 <= 2 ** 206
    /// @custom:ensures priceOfW(w1) <= priceOfW(w2)
    function priceOfWAntitone(uint256 w1, uint256 w2) internal pure {
        /// @custom:use divHalfDownAntitone(1000000000000000000000000000000000000, 1000000000000000000 + w2, 1000000000000000000 + w1)
        w1;
    }

    /// @custom:requires tick <= 6744
    /// @custom:ensures argOf(tick) == 4987541511039073 * (3372 - tick)
    function argOfValue(uint256 tick) internal pure {}

    /// TickLib.tickToPrice, with its value in terms of wOf.
    /// @custom:ensures tick <= 6744 && result == priceOfW(wOf(argOf(tick)))
    /// @custom:ensures result == priceAt(tick)
    /// @custom:ensures result == TickLib.tickToPrice(tick)
    /// @custom:ensures wOf(argOf(tick)) <= 2 ** 206
    function tickToPriceOf(uint256 tick) internal pure returns (uint256) {
        uint256 p = TickLib.tickToPrice(tick);
        /// @custom:reveal TickPriceSpec.priceOf(tick)
        /// @custom:use argOfValue(tick)
        /// @custom:use wLink(argOf(tick))
        /// @custom:use wBound(argOf(tick))
        return p;
    }

    /// tickToPriceOf for lemmas: ghost code must return wherever its requires hold.
    /// @custom:requires tick <= 6744
    /// @custom:succeeds-if tick <= 6744
    /// @custom:ensures result == priceOfW(wOf(argOf(tick))) && result == TickLib.tickToPrice(tick)
    /// @custom:ensures wOf(argOf(tick)) <= 2 ** 206
    function tickToPriceIn(uint256 tick) internal pure returns (uint256) {
        uint256 p = TickLib.tickToPrice(tick);
        /// @custom:reveal TickPriceSpec.priceOf(tick)
        /// @custom:use argOfValue(tick)
        /// @custom:use wLink(argOf(tick))
        /// @custom:use wBound(argOf(tick))
        return p;
    }

    function tickToPriceIsMonotonic(uint256 tick1, uint256 tick2) internal pure {
        uint256 p1 = tickToPriceOf(tick1);
        uint256 p2 = tickToPriceOf(tick2);
        if (tick1 < tick2) {
            /// @custom:use argOfValue(tick1)
            /// @custom:use argOfValue(tick2)
            /// @custom:use wMono(argOf(tick2), argOf(tick1))
            /// @custom:use priceOfWAntitone(wOf(argOf(tick1)), wOf(argOf(tick2)))
            /// @custom:assert p1 <= p2
            tick1;
        }
    }

    /// @custom:requires -M <= x && x <= M
    /// @custom:ensures wOf(x) <= 2 ** 206
    function wBound(int256 x) internal pure {
        /// @custom:reveal wOf(x)
        x;
        if (x >= 0) {
            /// @custom:use wPosRange(x)
            /// @custom:reveal wPos(x)
            x;
        } else {
            /// @custom:use wPosRange(-x)
            /// @custom:reveal wPos(-x)
            x;
        }
    }

    // ------------------------------------------------------------ PriceToTick.spec support

    /// tickToPrice(t) for 0 <= t <= 6744, in terms of wOf (tickToPriceOf proves it). The names
    /// are qualified: specs in TickLib inline this body in TickLib's scope (GAPS.md, math).
    function priceAt(int256 t) internal pure returns (uint256) {
        return TickToPriceRules.priceOfW(TickToPriceRules.wOf(4987541511039073 * (3372 - t)));
    }

    /// wOf is non-decreasing and tickToPrice's rounding of it non-increasing, wherever two wOf
    /// applications meet.
    /// @custom:broadcast
    /// @custom:trigger wOf(x), wOf(y)
    /// @custom:requires -M <= x && x <= y && y <= M
    /// @custom:ensures wOf(x) <= wOf(y) && priceOfW(wOf(y)) <= priceOfW(wOf(x))
    function priceMonoB(int256 x, int256 y) internal pure {
        /// @custom:use wMono(x, y)
        /// @custom:use wBound(y)
        /// @custom:use priceOfWAntitone(wOf(y), wOf(x))
        x;
    }

    /// @custom:ensures priceAt(6744) == 10 ** 18
    function maxTickPrice() internal pure {
        /// @custom:use wLink(-16817989975223754156)
        /// @custom:use wBound(-16817989975223754156)
        return;
    }

    /// The rounding priceToTick returns: the least multiple of s at least low.
    /// @custom:ensures s > 0 ==> (low + s - 1) / s * s >= low && (low + s - 1) / s * s < low + s
    /// @custom:ensures s > 0 ==> (low + s - 1) / s * s % s == 0
    /// @custom:ensures s > 0 ==> (low + s - 1) / s * s == 0 || (low + s - 1) / s * s >= s
    /// @custom:ensures s > 0 && low == 0 ==> (low + s - 1) / s * s == 0
    function ceilMul(uint256 low, uint256 s) internal pure {}

    /// Two multiples of s are equal or at least s apart.
    /// @custom:requires s > 0 && a % s == 0 && b % s == 0
    /// @custom:ensures b < a ==> b <= a - s
    function multGap(uint256 a, uint256 b, uint256 s) internal pure {}

    /// tickToPrice is non-decreasing, as a lemma over its spec application (which a returning
    /// call equals: pure-call linking).
    /// @custom:broadcast
    /// @custom:trigger TickLib.tickToPrice(t1), TickLib.tickToPrice(t2)
    /// @custom:requires t1 <= t2 && t2 <= 6744
    /// @custom:ensures TickLib.tickToPrice(t1) <= TickLib.tickToPrice(t2)
    function tickToPriceMonoB(uint256 t1, uint256 t2) internal pure {
        uint256 p1 = tickToPriceIn(t1);
        uint256 p2 = tickToPriceIn(t2);
        /// @custom:use argOfValue(t1)
        /// @custom:use argOfValue(t2)
        /// @custom:use wMono(argOf(t2), argOf(t1))
        /// @custom:use priceOfWAntitone(wOf(argOf(t1)), wOf(argOf(t2)))
        /// @custom:assert p1 <= p2
        p1;
    }

    /// tickToPrice(MAX_TICK) == 1e18, over its spec application.
    /// @custom:ensures TickLib.tickToPrice(6744) == 10 ** 18
    function tickToPriceAtMax() internal pure {
        uint256 p = TickLib.tickToPrice(6744);
        p;
    }
}
