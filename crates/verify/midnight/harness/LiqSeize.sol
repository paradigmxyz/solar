// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {WAD, ORACLE_PRICE_SCALE, maxLif} from "../src/libraries/ConstantsLib.sol";
import {CollateralParams} from "../src/interfaces/IMidnight.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";
import {LiqLemmas} from "./LiqLemmas.sol";
import {LiqSpec} from "./LiqSpec.sol";

/// Seizing lemmas of the liq area: what one liquidation does to the seized collateral's term of
/// LiqSpec.sum, over UtilsLib's opaque mulDivDown and mulDivUp (specs/Math.spec) with the proved
/// MulDivLemmas instances Certora's rules list as hints. c is the collateral before, s the seized
/// assets, p the price liquidate read, r the repaid units, lif the incentive factor and maxLif its
/// cap; seizedGiven says which of seizedAssets and repaidUnits the caller gave. Each lemma requires
/// what liquidate's own mulDiv calls established (their numerators fit), so a use discharges its
/// requires from the calls' contracts.
library LiqSeize {
    /// Multiplication is monotone on naturals.
    /// @custom:requires a <= c && b <= d
    /// @custom:ensures a * b <= c * d
    function mulLe(uint256 a, uint256 b, uint256 c, uint256 d) internal pure {}

    /// Bounds of maxLif for lltv <= WAD and cursor < WAD (created markets): WAD <= maxLif <= WAD^2 and
    /// lltv * maxLif <= WAD^2.
    /// @custom:broadcast-use MulDivLemmas.MulDivDef
    /// @custom:requires lltv <= WAD && cursor < WAD
    /// @custom:ensures maxLif(lltv, cursor) >= WAD && maxLif(lltv, cursor) <= WAD * WAD && lltv * maxLif(lltv, cursor) <= WAD * WAD
    function maxLifBounds(uint256 lltv, uint256 cursor) internal pure {
        /// @custom:use LiqSpec.lltvTimesMaxLif(lltv, cursor)
        /// @custom:use LiqLemmas.wadSquaredOverAtMostWad(WAD - UtilsLib.mulDivDown(cursor, WAD - lltv, WAD))
        return;
    }

    /// The repaid units cover the seized assets' value at lif: up(up(s, p, S), WAD, lif) <= r, with
    /// equality when the seized assets were given (r is computed from them), and by two round trips
    /// (InverseUpDown) when the repaid units were.
    /// @custom:requires lif >= WAD && lif <= WAD * WAD && r < 2 ** 128
    /// @custom:requires s * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires seizedGiven ==> r == UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif)
    /// @custom:requires seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:requires !seizedGiven ==> p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max
    /// @custom:requires !seizedGiven ==> s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
    /// @custom:ensures UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif) <= r
    /// @custom:ensures !seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) <= UtilsLib.mulDivDown(r, lif, WAD)
    function repaidCovers(uint256 s, uint256 p, uint256 lif, uint256 r, bool seizedGiven) internal pure {
        if (!seizedGiven) {
            /// @custom:use MulDivLemmas.mulDivDownDef(r, lif, WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivInverseUpDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
            /// @custom:assert UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) <= UtilsLib.mulDivDown(r, lif, WAD)
            /// @custom:assert UtilsLib.mulDivDown(r, lif, WAD) * WAD <= r * lif
            /// @custom:use mulLe(r, lif, 2 ** 128, WAD * WAD)
            /// @custom:assert UtilsLib.mulDivDown(r, lif, WAD) * WAD + (lif - 1) <= type(uint256).max
            /// @custom:use mulLe(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, UtilsLib.mulDivDown(r, lif, WAD), WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneA(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivDown(r, lif, WAD), WAD, lif)
            /// @custom:use MulDivLemmas.axiomMathMulDivInverseUpDown(r, lif, WAD)
            return;
        }
    }

    /// LiqSpec.contribDown at the seized collateral drops by at most the repaid units (Healthiness'
    /// stayHealthyLiquidateSameBorrower: AddDownUp, MonotoneA, MonotoneBD with lltv * lif <= WAD^2).
    /// With p == 0 both terms are 0.
    /// @custom:requires s <= c && c < 2 ** 128 && r < 2 ** 128
    /// @custom:requires lltv <= WAD && cursor < WAD && lif >= WAD && lif <= maxLif(lltv, cursor)
    /// @custom:requires p != 0 ==> c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires seizedGiven ==> r == UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif)
    /// @custom:requires seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:requires !seizedGiven ==> p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max
    /// @custom:requires !seizedGiven ==> s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
    /// @custom:ensures LiqSpec.contribDown(c, p, lltv) <= LiqSpec.contribDown(c - s, p, lltv) + r
    function downDrop(uint256 c, uint256 s, uint256 p, uint256 lltv, uint256 cursor, uint256 lif, uint256 r, bool seizedGiven) internal pure {
        /// @custom:use maxLifBounds(lltv, cursor)
        /// @custom:use mulLe(lltv, lif, lltv, maxLif(lltv, cursor))
        /// @custom:assert lltv * lif <= WAD * WAD
        if (p == 0) {
            /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroB(c, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroB(c - s, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroA(lltv, WAD)
            return;
        }
        /// @custom:use mulLe(s, p, c, p)
        /// @custom:use mulLe(c - s, p, c, p)
        /// @custom:use repaidCovers(s, p, lif, r, seizedGiven)
        /// @custom:use MulDivLemmas.mulDivDownDef(c, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivDownDef(c - s, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivUpDef(s, p, ORACLE_PRICE_SCALE)
        /// @custom:assert UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) <= c * p / ORACLE_PRICE_SCALE + 1
        /// @custom:assert c * p / ORACLE_PRICE_SCALE + 1 <= 2 ** 140
        /// @custom:use mulLe(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), lltv, 2 ** 140, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE), lltv, 2 ** 140, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE), lltv, 2 ** 140, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), lltv, UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD)
        /// @custom:use MulDivLemmas.axiomMathMulDivAddDownUp(c - s, s, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivDownMonotoneA(UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), lltv, WAD)
        /// @custom:use MulDivLemmas.axiomMathMulDivAddDownUp(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), lltv, WAD)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneBD(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), lltv, WAD, WAD, lif)
        return;
    }

    /// LiqSpec.contribUp at the seized collateral drops by at most the repaid units
    /// (RealizableBadDebtLiquidate's liquidateRealizesBadDebt: AddUpUp, MonotoneA, MonotoneD with
    /// lif <= maxLif). With p == 0 both terms are 0.
    /// @custom:requires s <= c && c < 2 ** 128 && r < 2 ** 128
    /// @custom:requires lif >= WAD && lif <= maxLif(lltv, cursor) && maxLif(lltv, cursor) <= WAD * WAD
    /// @custom:requires p != 0 ==> c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires seizedGiven ==> r == UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif)
    /// @custom:requires seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:requires !seizedGiven ==> p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max
    /// @custom:requires !seizedGiven ==> s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
    /// @custom:ensures LiqSpec.contribUp(c, p, lltv, cursor) <= LiqSpec.contribUp(c - s, p, lltv, cursor) + r
    function upDrop(uint256 c, uint256 s, uint256 p, uint256 lltv, uint256 cursor, uint256 lif, uint256 r, bool seizedGiven) internal pure {
        if (p == 0) {
            /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroB(c, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroB(c - s, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(WAD, maxLif(lltv, cursor))
            return;
        }
        /// @custom:use mulLe(s, p, c, p)
        /// @custom:use mulLe(c - s, p, c, p)
        /// @custom:use repaidCovers(s, p, lif, r, seizedGiven)
        /// @custom:use MulDivLemmas.mulDivUpDef(c, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivUpDef(c - s, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivUpDef(s, p, ORACLE_PRICE_SCALE)
        /// @custom:assert UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE) <= 2 ** 140
        /// @custom:assert UtilsLib.mulDivUp(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) <= 2 ** 141
        /// @custom:use mulLe(UtilsLib.mulDivUp(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(c - s, p, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use MulDivLemmas.axiomMathMulDivAddUpUp(c - s, s, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneA(UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor))
        /// @custom:use MulDivLemmas.axiomMathMulDivAddUpUp(UtilsLib.mulDivUp(c - s, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor))
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneD(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif, maxLif(lltv, cursor))
        return;
    }

    /// At the repay cap (MaxRepaidHealthy's liquidateAtCapRestoresHealth): with the repaid units given
    /// and r >= up(g, WAD^2, WAD^2 - lif * lltv), the seized collateral's contribDown term drops by at
    /// most r - g (Certora's L1-L4: InverseUpDown, AddDownUp, MonotoneA, DownUpComposition, then
    /// RoundsUp and CeilLeOfMulGe). Stated under h, the hypotheses, so a use can sit where they may not hold.
    /// @custom:requires h ==> (s <= c && c < 2 ** 128 && r < 2 ** 128)
    /// @custom:requires h ==> (lltv < WAD && cursor < WAD && lif >= WAD && lif <= maxLif(lltv, cursor))
    /// @custom:requires h ==> (c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max)
    /// @custom:requires h ==> (p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max)
    /// @custom:requires h ==> (s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p))
    /// @custom:requires h ==> (lif * lltv < WAD * WAD && g * (WAD * WAD) + (WAD * WAD - lif * lltv - 1) <= type(uint256).max)
    /// @custom:requires h ==> (r >= UtilsLib.mulDivUp(g, WAD * WAD, WAD * WAD - lif * lltv))
    /// @custom:ensures h ==> (LiqSpec.contribDown(c, p, lltv) + g <= LiqSpec.contribDown(c - s, p, lltv) + r)
    function capDrop(uint256 c, uint256 s, uint256 p, uint256 lltv, uint256 cursor, uint256 lif, uint256 r, uint256 g, bool h) internal pure {
        if (h) {
            /// @custom:use maxLifBounds(lltv, cursor)
            /// @custom:use mulLe(s, p, c, p)
            /// @custom:use mulLe(c - s, p, c, p)
            /// @custom:use repaidCovers(s, p, lif, r, false)
            /// @custom:use MulDivLemmas.mulDivDownDef(c, p, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.mulDivDownDef(c - s, p, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.mulDivDownDef(r, lif, WAD)
            /// @custom:assert UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE) <= 2 ** 140
            /// @custom:assert UtilsLib.mulDivDown(r, lif, WAD) <= 2 ** 190
            /// @custom:assert UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivDown(r, lif, WAD) <= 2 ** 191
            /// @custom:use mulLe(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivDown(r, lif, WAD), lltv, 2 ** 191, WAD)
            /// @custom:use mulLe(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE), lltv, 2 ** 191, WAD)
            /// @custom:use mulLe(UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE), lltv, 2 ** 140, WAD)
            /// @custom:use mulLe(UtilsLib.mulDivDown(r, lif, WAD), lltv, 2 ** 190, WAD)
            /// @custom:use mulLe(r, lif * lltv, 2 ** 128, WAD * WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivAddDownUp(c - s, s, p, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivDownMonotoneA(UtilsLib.mulDivDown(c, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE) + UtilsLib.mulDivDown(r, lif, WAD), lltv, WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivAddDownUp(UtilsLib.mulDivDown(c - s, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivDown(r, lif, WAD), lltv, WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivDownUpComposition(r, lif, lltv, WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpRoundsUp(g, WAD * WAD, WAD * WAD - lif * lltv)
            /// @custom:assert r * (WAD * WAD - lif * lltv) >= g * (WAD * WAD)
            /// @custom:use mulLe(r, WAD * WAD - lif * lltv, r, WAD * WAD)
            /// @custom:assert r >= g
            /// @custom:assert r * (lif * lltv) <= (r - g) * (WAD * WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivCeilLeOfMulGe(r, lif * lltv, WAD * WAD, r - g)
            return;
        }
    }

    /// One liquidation's effect on a bitmap sum: the collateral arrays c (before) and d (after) differ
    /// only at k, and the bitmap b2 after is b, or b with bit k cleared where d[k] == 0. The sum then
    /// changes by the change of k's term.
    /// @custom:requires k < 128 && k < ps.length && ps[k].lltv <= WAD && ps[k].liquidationCursor < WAD
    /// @custom:requires forall uint256 j :: j < 128 && j != k ==> c[j] == d[j]
    /// @custom:requires b2 == b || (d[k] == 0 && b2 == UtilsLib.clearBit(b, k))
    /// @custom:ensures LiqSpec.sum(ps, d, b2, 128, up) + LiqSpec.t(ps, c, b, k, up) == LiqSpec.sum(ps, c, b, 128, up) + LiqSpec.t(ps, d, b, k, up)
    function seizeSum(CollateralParams[] memory ps, uint128[128] memory c, uint128[128] memory d, uint128 b, uint128 b2, uint256 k, bool up) internal pure {
        /// @custom:use LiqSpec.collPoint(ps, c, d, b, k, 128, up)
        /// @custom:use LiqSpec.bitPoint(ps, d, b, k, 128, up)
        /// @custom:use maxLifBounds(ps[k].lltv, ps[k].liquidationCursor)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(LiqSpec.priceOf(ps[k].oracle), ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(WAD, maxLif(ps[k].lltv, ps[k].liquidationCursor))
        /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroA(LiqSpec.priceOf(ps[k].oracle), ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroA(ps[k].lltv, WAD)
        /// @custom:assert d[k] == 0 ==> LiqSpec.term(ps, d, k, up) == 0
        return;
    }

    /// Setting bit k adds k's term (once) to the sum.
    /// @custom:requires k < 128 && n <= 128
    /// @custom:ensures LiqSpec.sum(ps, c, UtilsLib.setBit(b, k), n, up) + (k < n ? LiqSpec.t(ps, c, b, k, up) : 0) == LiqSpec.sum(ps, c, b, n, up) + (k < n ? LiqSpec.term(ps, c, k, up) : 0)
    function setBitPoint(CollateralParams[] memory ps, uint128[128] memory c, uint128 b, uint256 k, uint256 n, bool up) internal pure {
        uint128 e = UtilsLib.setBit(b, k);
        /// @custom:assert e == UtilsLib.setBit(b, k)
        /// @custom:reveal LiqSpec.sum(ps, c, b, 0, up)
        /// @custom:reveal LiqSpec.sum(ps, c, e, 0, up)
        uint256 j = 0;
        /// @custom:invariant j <= n
        /// @custom:invariant e == UtilsLib.setBit(b, k)
        /// @custom:invariant LiqSpec.sum(ps, c, e, j, up) + (k < j ? LiqSpec.t(ps, c, b, k, up) : 0) == LiqSpec.sum(ps, c, b, j, up) + (k < j ? LiqSpec.term(ps, c, k, up) : 0)
        /// @custom:decreases n - j
        while (j < n) {
            /// @custom:reveal LiqSpec.sum(ps, c, b, j + 1, up)
            /// @custom:reveal LiqSpec.sum(ps, c, e, j + 1, up)
            /// @custom:use LiqSpec.setBitKeeps(b, e, k, j)
            /// @custom:assert LiqSpec.t(ps, c, e, j, up) == (j == k ? LiqSpec.term(ps, c, k, up) : LiqSpec.t(ps, c, b, j, up))
            j = j + 1;
        }
    }

    /// A collateral's term is monotone in the collateral, where the larger one's term is computable
    /// (its numerators fit: where isHealthy, resp. the bad-debt loop, returns).
    /// @custom:requires c1 <= c2 && lltv <= WAD && cursor < WAD
    /// @custom:requires up ==> c2 * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max && UtilsLib.mulDivUp(c2, p, ORACLE_PRICE_SCALE) * WAD + (maxLif(lltv, cursor) - 1) <= type(uint256).max
    /// @custom:requires !up ==> c2 * p <= type(uint256).max && UtilsLib.mulDivDown(c2, p, ORACLE_PRICE_SCALE) * lltv <= type(uint256).max
    /// @custom:ensures up ==> LiqSpec.contribUp(c1, p, lltv, cursor) <= LiqSpec.contribUp(c2, p, lltv, cursor)
    /// @custom:ensures !up ==> LiqSpec.contribDown(c1, p, lltv) <= LiqSpec.contribDown(c2, p, lltv)
    function termMono(uint256 c1, uint256 c2, uint256 p, uint256 lltv, uint256 cursor, bool up) internal pure {
        /// @custom:use maxLifBounds(lltv, cursor)
        /// @custom:use mulLe(c1, p, c2, p)
        if (up) {
            /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneA(c1, c2, p, ORACLE_PRICE_SCALE)
            /// @custom:use mulLe(UtilsLib.mulDivUp(c1, p, ORACLE_PRICE_SCALE), WAD, UtilsLib.mulDivUp(c2, p, ORACLE_PRICE_SCALE), WAD)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneA(UtilsLib.mulDivUp(c1, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(c2, p, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor))
            return;
        }
        /// @custom:use MulDivLemmas.axiomMathMulDivDownMonotoneA(c1, c2, p, ORACLE_PRICE_SCALE)
        /// @custom:use mulLe(UtilsLib.mulDivDown(c1, p, ORACLE_PRICE_SCALE), lltv, UtilsLib.mulDivDown(c2, p, ORACLE_PRICE_SCALE), lltv)
        /// @custom:use MulDivLemmas.axiomMathMulDivDownMonotoneA(UtilsLib.mulDivDown(c1, p, ORACLE_PRICE_SCALE), UtilsLib.mulDivDown(c2, p, ORACLE_PRICE_SCALE), lltv, WAD)
        return;
    }

    /// One supplyCollateral's effect on a bitmap sum: the collateral arrays c (before) and d (after)
    /// differ only at k, where the collateral grows; the bitmap b2 after is b, or b with bit k set
    /// where c[k] == 0. The sum does not decrease: when bit k gets set, it gains k's term; otherwise
    /// k's term grows, where the new one is computable (fit, which the caller states).
    /// @custom:requires k < 128 && k < ps.length && ps[k].lltv <= WAD && ps[k].liquidationCursor < WAD
    /// @custom:requires forall uint256 j :: j < 128 && j != k ==> c[j] == d[j]
    /// @custom:requires c[k] <= d[k]
    /// @custom:requires b2 == b || (c[k] == 0 && b2 == UtilsLib.setBit(b, k))
    /// @custom:requires fit && up ==> d[k] * LiqSpec.priceOf(ps[k].oracle) + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max && UtilsLib.mulDivUp(d[k], LiqSpec.priceOf(ps[k].oracle), ORACLE_PRICE_SCALE) * WAD + (maxLif(ps[k].lltv, ps[k].liquidationCursor) - 1) <= type(uint256).max
    /// @custom:requires fit && !up ==> d[k] * LiqSpec.priceOf(ps[k].oracle) <= type(uint256).max && UtilsLib.mulDivDown(d[k], LiqSpec.priceOf(ps[k].oracle), ORACLE_PRICE_SCALE) * ps[k].lltv <= type(uint256).max
    /// @custom:ensures b2 != b || fit ==> LiqSpec.sum(ps, d, b2, 128, up) >= LiqSpec.sum(ps, c, b, 128, up)
    function supplySum(CollateralParams[] memory ps, uint128[128] memory c, uint128[128] memory d, uint128 b, uint128 b2, uint256 k, bool up, bool fit) internal pure {
        /// @custom:use LiqSpec.collPoint(ps, c, d, b, k, 128, up)
        /// @custom:use maxLifBounds(ps[k].lltv, ps[k].liquidationCursor)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(LiqSpec.priceOf(ps[k].oracle), ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(WAD, maxLif(ps[k].lltv, ps[k].liquidationCursor))
        /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroA(LiqSpec.priceOf(ps[k].oracle), ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivDownZeroA(ps[k].lltv, WAD)
        if (b2 != b) {
            /// @custom:use setBitPoint(ps, d, b, k, 128, up)
            /// @custom:assert c[k] == 0 && LiqSpec.term(ps, c, k, up) == 0
            return;
        }
        if (fit) {
            /// @custom:use termMono(c[k], d[k], LiqSpec.priceOf(ps[k].oracle), ps[k].lltv, ps[k].liquidationCursor, up)
            /// @custom:assert LiqSpec.term(ps, c, k, up) <= LiqSpec.term(ps, d, k, up)
            return;
        }
    }

    /// PostDropRealizableBadDebt's dropped prices: oracle o answers q, every other oracle its fixed
    /// price.
    function priceQ(CollateralParams[] memory ps, uint256 k, address o, uint256 q) internal pure returns (uint256) {
        return ps[k].oracle == o ? q : LiqSpec.priceOf(ps[k].oracle);
    }

    /// The bad-debt loop's term of collateral k at the dropped prices.
    function termQ(CollateralParams[] memory ps, uint128[128] memory c, uint256 k, address o, uint256 q) internal pure returns (uint256) {
        return LiqSpec.contribUp(c[k], priceQ(ps, k, o, q), ps[k].lltv, ps[k].liquidationCursor);
    }

    /// termQ when bit k of b is set, else 0.
    function tQ(CollateralParams[] memory ps, uint128[128] memory c, uint256 b, uint256 k, address o, uint256 q) internal pure returns (uint256) {
        return LiqSpec.bitOf(b, k) ? termQ(ps, c, k, o, q) : 0;
    }

    /// LiqSpec.sum(ps, c, b, n, true) at the dropped prices.
    /// @custom:opaque
    /// @custom:unbounded
    /// @custom:decreases n
    function sumQ(CollateralParams[] memory ps, uint128[128] memory c, uint256 b, uint256 n, address o, uint256 q) internal pure returns (uint256) {
        return n == 0 ? 0 : sumQ(ps, c, b, n - 1, o, q) + tQ(ps, c, b, n - 1, o, q);
    }

    /// LiqSpec.zeroSum for sumQ.
    /// @custom:ensures sumQ(ps, c, 0, n, o, q) == 0
    function zeroSumQ(CollateralParams[] memory ps, uint128[128] memory c, uint256 n, address o, uint256 q) internal pure {
        /// @custom:reveal sumQ(ps, c, 0, 0, o, q)
        uint256 j = 0;
        /// @custom:invariant j <= n
        /// @custom:invariant sumQ(ps, c, 0, j, o, q) == 0
        /// @custom:decreases n - j
        while (j < n) {
            /// @custom:reveal sumQ(ps, c, 0, j + 1, o, q)
            /// @custom:use LiqSpec.bitOfZero(j)
            j = j + 1;
        }
    }

    /// LiqSpec.bitPoint for sumQ.
    /// @custom:requires k < 128 && n <= 128
    /// @custom:ensures sumQ(ps, c, b, n, o, q) == sumQ(ps, c, UtilsLib.clearBit(b, k), n, o, q) + (k < n ? tQ(ps, c, b, k, o, q) : 0)
    function bitPointQ(CollateralParams[] memory ps, uint128[128] memory c, uint128 b, uint256 k, uint256 n, address o, uint256 q) internal pure {
        uint128 e = UtilsLib.clearBit(b, k);
        /// @custom:assert e == UtilsLib.clearBit(b, k)
        /// @custom:reveal sumQ(ps, c, b, 0, o, q)
        /// @custom:reveal sumQ(ps, c, e, 0, o, q)
        uint256 j = 0;
        /// @custom:invariant j <= n
        /// @custom:invariant e == UtilsLib.clearBit(b, k)
        /// @custom:invariant sumQ(ps, c, b, j, o, q) == sumQ(ps, c, e, j, o, q) + (k < j ? tQ(ps, c, b, k, o, q) : 0)
        /// @custom:decreases n - j
        while (j < n) {
            /// @custom:reveal sumQ(ps, c, b, j + 1, o, q)
            /// @custom:reveal sumQ(ps, c, e, j + 1, o, q)
            /// @custom:use LiqSpec.clearBitKeeps(b, e, k, j)
            /// @custom:assert tQ(ps, c, e, j, o, q) == (j == k ? 0 : tQ(ps, c, b, j, o, q))
            j = j + 1;
        }
    }

    /// LiqSpec.collPoint for sumQ.
    /// @custom:requires n <= 128
    /// @custom:requires forall uint256 j :: j < 128 && j != k ==> c[j] == d[j]
    /// @custom:ensures sumQ(ps, c, b, n, o, q) + (k < n ? tQ(ps, d, b, k, o, q) : 0) == sumQ(ps, d, b, n, o, q) + (k < n ? tQ(ps, c, b, k, o, q) : 0)
    function collPointQ(CollateralParams[] memory ps, uint128[128] memory c, uint128[128] memory d, uint256 b, uint256 k, uint256 n, address o, uint256 q) internal pure {
        /// @custom:reveal sumQ(ps, c, b, 0, o, q)
        /// @custom:reveal sumQ(ps, d, b, 0, o, q)
        uint256 j = 0;
        /// @custom:invariant j <= n
        /// @custom:invariant sumQ(ps, c, b, j, o, q) + (k < j ? tQ(ps, d, b, k, o, q) : 0) == sumQ(ps, d, b, j, o, q) + (k < j ? tQ(ps, c, b, k, o, q) : 0)
        /// @custom:decreases n - j
        while (j < n) {
            /// @custom:reveal sumQ(ps, c, b, j + 1, o, q)
            /// @custom:reveal sumQ(ps, d, b, j + 1, o, q)
            /// @custom:assert j != k ==> c[j] == d[j]
            j = j + 1;
        }
    }

    /// seizeSum for sumQ.
    /// @custom:requires k < 128 && k < ps.length && ps[k].lltv <= WAD && ps[k].liquidationCursor < WAD
    /// @custom:requires forall uint256 j :: j < 128 && j != k ==> c[j] == d[j]
    /// @custom:requires b2 == b || (d[k] == 0 && b2 == UtilsLib.clearBit(b, k))
    /// @custom:ensures sumQ(ps, d, b2, 128, o, q) + tQ(ps, c, b, k, o, q) == sumQ(ps, c, b, 128, o, q) + tQ(ps, d, b, k, o, q)
    function seizeSumQ(CollateralParams[] memory ps, uint128[128] memory c, uint128[128] memory d, uint128 b, uint128 b2, uint256 k, address o, uint256 q) internal pure {
        /// @custom:use collPointQ(ps, c, d, b, k, 128, o, q)
        /// @custom:use bitPointQ(ps, d, b, k, 128, o, q)
        /// @custom:use maxLifBounds(ps[k].lltv, ps[k].liquidationCursor)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(priceQ(ps, k, o, q), ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(WAD, maxLif(ps[k].lltv, ps[k].liquidationCursor))
        /// @custom:assert d[k] == 0 ==> termQ(ps, d, k, o, q) == 0
        return;
    }

    /// The bad-debt term is monotone in the price, where it is computable at the higher one.
    /// @custom:requires q <= p && lltv <= WAD && cursor < WAD
    /// @custom:requires c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max && UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE) * WAD + (maxLif(lltv, cursor) - 1) <= type(uint256).max
    /// @custom:ensures LiqSpec.contribUp(c, q, lltv, cursor) <= LiqSpec.contribUp(c, p, lltv, cursor)
    function termPriceMono(uint256 c, uint256 q, uint256 p, uint256 lltv, uint256 cursor) internal pure {
        /// @custom:use maxLifBounds(lltv, cursor)
        /// @custom:use mulLe(c, q, c, p)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneB(c, q, p, ORACLE_PRICE_SCALE)
        /// @custom:use mulLe(UtilsLib.mulDivUp(c, q, ORACLE_PRICE_SCALE), WAD, UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE), WAD)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneA(UtilsLib.mulDivUp(c, q, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(c, p, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor))
        return;
    }

    /// upDrop at a dropped price q <= p (PostDropRealizableBadDebt): seized at p, the term at q drops
    /// by at most the repaid units (AddUpUp at q, MonotoneB from q to p, MonotoneD, InverseUpDown).
    /// @custom:requires q <= p && s <= c && c < 2 ** 128 && r < 2 ** 128
    /// @custom:requires lif >= WAD && lif <= maxLif(lltv, cursor) && maxLif(lltv, cursor) <= WAD * WAD
    /// @custom:requires p != 0 ==> c * p + (ORACLE_PRICE_SCALE - 1) <= type(uint256).max
    /// @custom:requires seizedGiven ==> r == UtilsLib.mulDivUp(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif)
    /// @custom:requires seizedGiven ==> UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) * WAD + (lif - 1) <= type(uint256).max
    /// @custom:requires !seizedGiven ==> p != 0 && r * lif <= type(uint256).max && UtilsLib.mulDivDown(r, lif, WAD) * ORACLE_PRICE_SCALE <= type(uint256).max
    /// @custom:requires !seizedGiven ==> s == UtilsLib.mulDivDown(UtilsLib.mulDivDown(r, lif, WAD), ORACLE_PRICE_SCALE, p)
    /// @custom:ensures LiqSpec.contribUp(c, q, lltv, cursor) <= LiqSpec.contribUp(c - s, q, lltv, cursor) + r
    function upDropQ(uint256 c, uint256 s, uint256 p, uint256 q, uint256 lltv, uint256 cursor, uint256 lif, uint256 r, bool seizedGiven) internal pure {
        if (q == 0) {
            /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroB(c, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroB(c - s, ORACLE_PRICE_SCALE)
            /// @custom:use MulDivLemmas.axiomMathMulDivUpZeroA(WAD, maxLif(lltv, cursor))
            return;
        }
        /// @custom:use mulLe(s, p, c, p)
        /// @custom:use mulLe(s, q, s, p)
        /// @custom:use mulLe(c, q, c, p)
        /// @custom:use mulLe(c - s, q, c, p)
        /// @custom:use repaidCovers(s, p, lif, r, seizedGiven)
        /// @custom:use MulDivLemmas.mulDivUpDef(c, q, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivUpDef(c - s, q, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivUpDef(s, q, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.mulDivUpDef(s, p, ORACLE_PRICE_SCALE)
        /// @custom:assert UtilsLib.mulDivUp(c, q, ORACLE_PRICE_SCALE) <= 2 ** 140
        /// @custom:assert UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE) <= 2 ** 140
        /// @custom:assert UtilsLib.mulDivUp(c - s, q, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, q, ORACLE_PRICE_SCALE) <= 2 ** 141
        /// @custom:use mulLe(UtilsLib.mulDivUp(c - s, q, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, q, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(c, q, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(c - s, q, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(s, q, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use mulLe(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, 2 ** 141, WAD)
        /// @custom:use MulDivLemmas.axiomMathMulDivAddUpUp(c - s, s, q, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneA(UtilsLib.mulDivUp(c, q, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(c - s, q, ORACLE_PRICE_SCALE) + UtilsLib.mulDivUp(s, q, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor))
        /// @custom:use MulDivLemmas.axiomMathMulDivAddUpUp(UtilsLib.mulDivUp(c - s, q, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(s, q, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor))
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneB(s, q, p, ORACLE_PRICE_SCALE)
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneA(UtilsLib.mulDivUp(s, q, ORACLE_PRICE_SCALE), UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, maxLif(lltv, cursor))
        /// @custom:use MulDivLemmas.axiomMathMulDivUpMonotoneD(UtilsLib.mulDivUp(s, p, ORACLE_PRICE_SCALE), WAD, lif, maxLif(lltv, cursor))
        return;
    }
}
