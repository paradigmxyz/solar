// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {WAD, ORACLE_PRICE_SCALE, maxLif} from "../src/libraries/ConstantsLib.sol";
import {CollateralParams} from "../src/interfaces/IMidnight.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// Spec-only functions of the liq area, loaded with @custom:spec-import (never compiled into
/// Midnight). Opaque functions without parameters are uninterpreted constants: a property proved for
/// them holds for every value, the way a rule's free variables do.
library LiqSpec {
    /// The market id of the tracked position.
    /// @custom:opaque
    function trackedId() internal pure returns (bytes32) {
        return bytes32(0);
    }

    /// The user of the tracked position.
    /// @custom:opaque
    function trackedUser() internal pure returns (address) {
        return address(0);
    }

    /// Whether the oracle prices are fixed for the transaction (Certora's per-oracle price ghost):
    /// statement assumes tie each price() answer to priceOf(oracle) only under it, so every proof
    /// still covers the model where it is false, which constrains nothing.
    /// @custom:opaque
    function fixedPrices() internal pure returns (bool) {
        return false;
    }

    /// The fixed price of an oracle.
    /// @custom:opaque
    function priceOf(address oracle) internal pure returns (uint256) {
        return uint256(uint160(oracle));
    }

    /// maxDebt's term for one collateral: collateral value at price, times lltv, rounded down twice.
    function contribDown(uint256 c, uint256 p, uint256 lltv) internal pure returns (uint256) {
        return UtilsLib.mulDivDown(UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE), lltv, WAD);
    }

    /// The bad-debt loop's term: collateral value rounded up, divided by maxLif, rounded up.
    function contribUp(uint256 c, uint256 p, uint256 lltv, uint256 cursor) internal pure returns (uint256) {
        return UtilsLib.mulDivUp(UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor));
    }

    /// Bit k of b is set (Certora's Utils.getBit). Opaque, so the sums' steps are propositional;
    /// clearBitKeeps, bitOfZero and msbIsSet give what the proofs need about it.
    /// @custom:opaque
    function bitOf(uint256 b, uint256 k) internal pure returns (bool) {
        return b & (1 << k) != 0;
    }

    /// Collateral k's term at the fixed prices: contribUp (up) or contribDown.
    function term(CollateralParams[] memory ps, uint128[128] memory c, uint256 k, bool up) internal pure returns (uint256) {
        return up ? contribUp(c[k], priceOf(ps[k].oracle), ps[k].lltv, ps[k].liquidationCursor) : contribDown(c[k], priceOf(ps[k].oracle), ps[k].lltv);
    }

    /// Collateral k's term when bit k of b is set, else 0.
    function t(CollateralParams[] memory ps, uint128[128] memory c, uint256 b, uint256 k, bool up) internal pure returns (uint256) {
        return bitOf(b, k) ? term(ps, c, k, up) : 0;
    }

    /// Sum of the terms of the set bits of b below n: maxDebt (up false, isHealthy's and liquidate's
    /// sum) or the bad-debt loop's sum (up true) over a position's activated collaterals, for any
    /// number of collaterals (n = 128 covers every bit of a uint128 bitmap). Unbounded: an
    /// application is the mathematical sum, so a reveal equates it with its body everywhere.
    /// @custom:opaque
    /// @custom:unbounded
    /// @custom:decreases n
    function sum(CollateralParams[] memory ps, uint128[128] memory c, uint256 b, uint256 n, bool up) internal pure returns (uint256) {
        return n == 0 ? 0 : sum(ps, c, b, n - 1, up) + t(ps, c, b, n - 1, up);
    }

    /// clearBit(b, i) keeps every bit k of b but i, and clears bit i.
    /// @custom:requires bit < 128 && cleared == UtilsLib.clearBit(bitmap, bit)
    /// @custom:ensures k < 128 ==> (bitOf(cleared, k) == (bitOf(bitmap, k) && k != bit))
    function clearBitKeeps(uint128 bitmap, uint128 cleared, uint256 bit, uint256 k) internal pure {
        /// @custom:reveal bitOf(cleared, k)
        /// @custom:reveal bitOf(bitmap, k)
        return;
    }

    /// clearBitKeeps where its requires hold (for a use after a write that only some paths make).
    /// @custom:ensures (bit < 128 && cleared == UtilsLib.clearBit(bitmap, bit) && k < 128) ==> (bitOf(cleared, k) == (bitOf(bitmap, k) && k != bit))
    function clearBitKeepsIf(uint128 bitmap, uint128 cleared, uint256 bit, uint256 k) internal pure {
        if (bit < 128 && cleared == UtilsLib.clearBit(bitmap, bit)) {
            /// @custom:use clearBitKeeps(bitmap, cleared, bit, k)
            return;
        }
    }

    /// setBit(b, i) keeps every bit k of b and sets bit i.
    /// @custom:requires bit < 128 && set == UtilsLib.setBit(bitmap, bit)
    /// @custom:ensures k < 128 ==> (bitOf(set, k) == (bitOf(bitmap, k) || k == bit))
    function setBitKeeps(uint128 bitmap, uint128 set, uint256 bit, uint256 k) internal pure {
        /// @custom:reveal bitOf(set, k)
        /// @custom:reveal bitOf(bitmap, k)
        return;
    }

    /// The zero bitmap has no bit set.
    /// @custom:ensures !bitOf(0, k)
    function bitOfZero(uint256 k) internal pure {
        /// @custom:reveal bitOf(0, k)
        return;
    }

    /// setBitKeeps where its requires hold.
    /// @custom:ensures (bit < 128 && set == UtilsLib.setBit(bitmap, bit) && k < 128) ==> (bitOf(set, k) == (bitOf(bitmap, k) || k == bit))
    function setBitKeepsIf(uint128 bitmap, uint128 set, uint256 bit, uint256 k) internal pure {
        if (bit < 128 && set == UtilsLib.setBit(bitmap, bit)) {
            /// @custom:use setBitKeeps(bitmap, set, bit, k)
            return;
        }
    }

    /// A bitmap that clearing bit k empties had only bit k (or nothing).
    /// @custom:ensures (k < 128 && cleared == UtilsLib.clearBit(b, k) && cleared == 0 && b != 0) ==> b == (1 << k)
    function onlyBitIf(uint128 b, uint128 cleared, uint256 k) internal pure {
        if (k < 128 && cleared == UtilsLib.clearBit(b, k) && cleared == 0 && b != 0) {
            /// @custom:assert b == (1 << k)
            return;
        }
    }

    /// bitOfZero as a broadcast lemma (for the constructor's check of an invariant over bitOf).
    /// @custom:broadcast
    /// @custom:ensures !bitOf(0, k)
    function bitOfZeroAll(uint256 k) internal pure {
        /// @custom:reveal bitOf(0, k)
        return;
    }

    /// UtilsLib.msb of a nonzero bitmap is a set bit below 128.
    /// @custom:requires b != 0
    /// @custom:ensures UtilsLib.msb(b) < 128 && bitOf(b, UtilsLib.msb(b))
    function msbIsSet(uint128 b) internal pure {
        uint256 m = UtilsLib.msb(b);
        /// @custom:reveal bitOf(b, m)
        /// @custom:assert m < 128 && bitOf(b, m)
        return;
    }

    /// The zero bitmap sums to 0.
    /// @custom:ensures sum(ps, c, 0, n, up) == 0
    function zeroSum(CollateralParams[] memory ps, uint128[128] memory c, uint256 n, bool up) internal pure {
        /// @custom:reveal sum(ps, c, 0, 0, up)
        uint256 j = 0;
        /// @custom:invariant j <= n
        /// @custom:invariant sum(ps, c, 0, j, up) == 0
        /// @custom:decreases n - j
        while (j < n) {
            /// @custom:reveal sum(ps, c, 0, j + 1, up)
            /// @custom:use bitOfZero(j)
            j = j + 1;
        }
    }

    /// A sum of uint256 terms is not negative (sum's applications are mathematical integers).
    /// @custom:ensures sum(ps, c, b, n, up) >= 0
    function sumNonNeg(CollateralParams[] memory ps, uint128[128] memory c, uint256 b, uint256 n, bool up) internal pure {
        /// @custom:reveal sum(ps, c, b, 0, up)
        uint256 j = 0;
        /// @custom:invariant j <= n
        /// @custom:invariant sum(ps, c, b, j, up) >= 0
        /// @custom:decreases n - j
        while (j < n) {
            /// @custom:reveal sum(ps, c, b, j + 1, up)
            j = j + 1;
        }
    }

    /// Clearing bit k < n removes exactly its term from the sum.
    /// @custom:requires k < 128 && n <= 128
    /// @custom:ensures sum(ps, c, b, n, up) == sum(ps, c, UtilsLib.clearBit(b, k), n, up) + (k < n ? t(ps, c, b, k, up) : 0)
    function bitPoint(CollateralParams[] memory ps, uint128[128] memory c, uint128 b, uint256 k, uint256 n, bool up) internal pure {
        uint128 e = UtilsLib.clearBit(b, k);
        /// @custom:assert e == UtilsLib.clearBit(b, k)
        /// @custom:reveal sum(ps, c, b, 0, up)
        /// @custom:reveal sum(ps, c, e, 0, up)
        uint256 j = 0;
        /// @custom:invariant j <= n
        /// @custom:invariant e == UtilsLib.clearBit(b, k)
        /// @custom:invariant sum(ps, c, b, j, up) == sum(ps, c, e, j, up) + (k < j ? t(ps, c, b, k, up) : 0)
        /// @custom:decreases n - j
        while (j < n) {
            /// @custom:reveal sum(ps, c, b, j + 1, up)
            /// @custom:reveal sum(ps, c, e, j + 1, up)
            /// @custom:use clearBitKeeps(b, e, k, j)
            /// @custom:assert t(ps, c, e, j, up) == (j == k ? 0 : t(ps, c, b, j, up))
            j = j + 1;
        }
    }

    /// Every bit below 128 of the full uint128 bitmap is set.
    /// @custom:ensures k < 128 ==> bitOf(type(uint128).max, k)
    function bitOfFull(uint256 k) internal pure {
        /// @custom:reveal bitOf(type(uint128).max, k)
        return;
    }

    /// With a collateral bit set exactly where the collateral is nonzero (CollateralBitmap's
    /// nonZeroCollateralsAreActivated), the maxDebt sum over the bitmap equals the sum over every
    /// collateral below n (a zero collateral's term is 0).
    /// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownZeroA
    /// @custom:requires n <= 128
    /// @custom:requires forall uint256 j :: j < 128 ==> (c[j] != 0 <==> bitOf(b, j))
    /// @custom:ensures sum(ps, c, b, n, false) == sum(ps, c, type(uint128).max, n, false)
    function bitmapSumIsFullSum(CollateralParams[] memory ps, uint128[128] memory c, uint256 b, uint256 n) internal pure {
        /// @custom:reveal sum(ps, c, b, 0, false)
        /// @custom:reveal sum(ps, c, type(uint128).max, 0, false)
        uint256 j = 0;
        /// @custom:invariant j <= n
        /// @custom:invariant sum(ps, c, b, j, false) == sum(ps, c, type(uint128).max, j, false)
        /// @custom:decreases n - j
        while (j < n) {
            /// @custom:reveal sum(ps, c, b, j + 1, false)
            /// @custom:reveal sum(ps, c, type(uint128).max, j + 1, false)
            /// @custom:use bitOfFull(j)
            /// @custom:assert c[j] != 0 <==> bitOf(b, j)
            /// @custom:assert c[j] == 0 ==> term(ps, c, j, false) == 0
            /// @custom:assert t(ps, c, b, j, false) == t(ps, c, type(uint128).max, j, false)
            j = j + 1;
        }
    }

    /// Changing collateral k only (c and d agree elsewhere) changes the sum by the change of its
    /// term.
    /// @custom:requires n <= 128
    /// @custom:requires forall uint256 j :: j < 128 && j != k ==> c[j] == d[j]
    /// @custom:ensures sum(ps, c, b, n, up) + (k < n ? t(ps, d, b, k, up) : 0) == sum(ps, d, b, n, up) + (k < n ? t(ps, c, b, k, up) : 0)
    function collPoint(CollateralParams[] memory ps, uint128[128] memory c, uint128[128] memory d, uint256 b, uint256 k, uint256 n, bool up) internal pure {
        /// @custom:reveal sum(ps, c, b, 0, up)
        /// @custom:reveal sum(ps, d, b, 0, up)
        uint256 j = 0;
        /// @custom:invariant j <= n
        /// @custom:invariant sum(ps, c, b, j, up) + (k < j ? t(ps, d, b, k, up) : 0) == sum(ps, d, b, j, up) + (k < j ? t(ps, c, b, k, up) : 0)
        /// @custom:decreases n - j
        while (j < n) {
            /// @custom:reveal sum(ps, c, b, j + 1, up)
            /// @custom:reveal sum(ps, d, b, j + 1, up)
            /// @custom:assert j != k ==> c[j] == d[j]
            j = j + 1;
        }
    }

    /// lltv * maxLif <= WAD^2 for lltv <= WAD and cursor < WAD (ExactMath's
    /// lifTimesLltvIsLessThanOrEqualToOne, which Certora assumes in RealizableBadDebt).
    /// @custom:broadcast-use MulDivLemmas.MulDivDef
    /// @custom:requires lltv <= WAD && cursor < WAD
    /// @custom:ensures lltv * maxLif(lltv, cursor) <= WAD * WAD
    /// @custom:ensures maxLif(lltv, cursor) > 0
    function lltvTimesMaxLif(uint256 lltv, uint256 cursor) internal pure {}

    /// One collateral's maxDebt term is at most its bad-debt term:
    /// down(down(c, p, S), lltv, W) <= down(up(c, p, S), lltv, W) <= up(up(c, p, S), lltv, W)
    /// <= up(up(c, p, S), W, maxLif) since lltv * maxLif <= W^2. Requires the applications the
    /// bad-debt loop makes to return (their numerators fit).
    /// @custom:broadcast-use MulDivLemmas.MulDivDef
    /// @custom:requires lltv <= WAD && cursor < WAD
    /// @custom:requires c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE) * WAD + (maxLif(lltv, cursor) - 1) <= type(uint256).max
    /// @custom:ensures contribDown(c, p, lltv) <= contribUp(c, p, lltv, cursor)
    function termLe(uint256 c, uint256 p, uint256 lltv, uint256 cursor) internal pure {
        /// @custom:use lltvTimesMaxLif(lltv, cursor)
        return;
    }

    /// termLe where its preconditions hold, as a lemma whose requires always hold (for @custom:use
    /// on paths where the parameter bounds are only known under a hypothesis).
    /// @custom:broadcast-use MulDivLemmas.MulDivDef
    /// @custom:ensures (lltv <= WAD && cursor < WAD && c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max && UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE) * WAD + (maxLif(lltv, cursor) - 1) <= type(uint256).max) ==> contribDown(c, p, lltv) <= contribUp(c, p, lltv, cursor)
    function termLeIf(uint256 c, uint256 p, uint256 lltv, uint256 cursor) internal pure {
        if (lltv <= WAD && cursor < WAD && c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max) {
            /// @custom:use lltvTimesMaxLif(lltv, cursor)
            return;
        }
    }
}
