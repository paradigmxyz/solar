// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {Market, CollateralParams, Position} from "../src/interfaces/IMidnight.sol";
import {IOracle} from "../src/interfaces/IOracle.sol";
import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {ORACLE_PRICE_SCALE, WAD, maxLif} from "../src/libraries/ConstantsLib.sol";

/// Bitmap-sum rules of the liq area (alt/liq-sum.spec), over LiqSpec.sum: S(b, up) below is
/// LiqSpec.sum(market.collateralParams, _position.collateral, b, 128, up), the sum of the terms of
/// the set bits of b at the fixed prices (up: the bad-debt loop's term; else maxDebt's).
/// @custom:spec-import ./LiqSpec.sol
contract MidnightSum is Midnight {
    using UtilsLib for uint256;
    using UtilsLib for uint128;

    /// Certora's MidnightWrapper.realizableBadDebt: the bad-debt loop of liquidate (its term is
    /// computed into a local first). With the prices fixed it returns debt - S(bitmap, true) floored
    /// at 0, and the maxDebt sum over the processed bits is at most the bad-debt one.
    /// @custom:ensures LiqSpec.fixedPrices() ==> result == (position[id][borrower].debt > LiqSpec.sum(market.collateralParams, position[id][borrower].collateral, position[id][borrower].collateralBitmap, 128, true) ? position[id][borrower].debt - LiqSpec.sum(market.collateralParams, position[id][borrower].collateral, position[id][borrower].collateralBitmap, 128, true) : 0)
    /// @custom:requires forall uint256 k :: k < market.collateralParams.length ==> market.collateralParams[k].lltv <= WAD && market.collateralParams[k].liquidationCursor < WAD
    /// @custom:ensures LiqSpec.fixedPrices() ==> LiqSpec.sum(market.collateralParams, position[id][borrower].collateral, position[id][borrower].collateralBitmap, 128, false) <= LiqSpec.sum(market.collateralParams, position[id][borrower].collateral, position[id][borrower].collateralBitmap, 128, true)
    function realizableBadDebtOf(Market memory market, bytes32 id, address borrower) public view returns (uint256) {
        Position storage _position = position[id][borrower];
        uint256 badDebt = _position.debt;
        uint128 _collateralBitmap = _position.collateralBitmap;
        /// @custom:invariant LiqSpec.fixedPrices() ==> badDebt == (_position.debt > LiqSpec.sum(market.collateralParams, _position.collateral, _position.collateralBitmap, 128, true) - LiqSpec.sum(market.collateralParams, _position.collateral, _collateralBitmap, 128, true) ? _position.debt - (LiqSpec.sum(market.collateralParams, _position.collateral, _position.collateralBitmap, 128, true) - LiqSpec.sum(market.collateralParams, _position.collateral, _collateralBitmap, 128, true)) : 0)
        /// @custom:invariant LiqSpec.fixedPrices() ==> LiqSpec.sum(market.collateralParams, _position.collateral, _position.collateralBitmap, 128, false) - LiqSpec.sum(market.collateralParams, _position.collateral, _collateralBitmap, 128, false) <= LiqSpec.sum(market.collateralParams, _position.collateral, _position.collateralBitmap, 128, true) - LiqSpec.sum(market.collateralParams, _position.collateral, _collateralBitmap, 128, true)
        while (_collateralBitmap != 0) {
            uint256 i = UtilsLib.msb(_collateralBitmap);
            /// @custom:use LiqSpec.msbIsSet(_collateralBitmap)
            CollateralParams memory _collateralParam = market.collateralParams[i];
            uint256 price = IOracle(_collateralParam.oracle).price();
            /// @custom:assume LiqSpec.fixedPrices() ==> price == LiqSpec.priceOf(_collateralParam.oracle)
            uint256 _collateral = _position.collateral[i];
            uint256 term = _collateral.mulDivUp(price, ORACLE_PRICE_SCALE)
                .mulDivUp(WAD, maxLif(_collateralParam.lltv, _collateralParam.liquidationCursor));
            /// @custom:assert LiqSpec.fixedPrices() ==> term == LiqSpec.term(market.collateralParams, _position.collateral, i, true)
            /// @custom:use LiqSpec.termLeIf(_collateral, price, _collateralParam.lltv, _collateralParam.liquidationCursor)
            badDebt = badDebt.zeroFloorSub(term);
            uint128 prev = _collateralBitmap;
            /// @custom:use LiqSpec.bitPoint(market.collateralParams, _position.collateral, prev, i, 128, true)
            /// @custom:use LiqSpec.bitPoint(market.collateralParams, _position.collateral, prev, i, 128, false)
            _collateralBitmap = _collateralBitmap.clearBit(i);
            /// @custom:assert _collateralBitmap == UtilsLib.clearBit(prev, i)
            /// @custom:assert LiqSpec.sum(market.collateralParams, _position.collateral, prev, 128, true) == LiqSpec.sum(market.collateralParams, _position.collateral, _collateralBitmap, 128, true) + LiqSpec.term(market.collateralParams, _position.collateral, i, true)
            /// @custom:assert LiqSpec.sum(market.collateralParams, _position.collateral, prev, 128, false) == LiqSpec.sum(market.collateralParams, _position.collateral, _collateralBitmap, 128, false) + LiqSpec.term(market.collateralParams, _position.collateral, i, false)
            /// @custom:assert LiqSpec.fixedPrices() ==> LiqSpec.term(market.collateralParams, _position.collateral, i, false) == LiqSpec.contribDown(_collateral, price, _collateralParam.lltv)
        }
        /// @custom:use LiqSpec.zeroSum(market.collateralParams, _position.collateral, 128, true)
        /// @custom:use LiqSpec.zeroSum(market.collateralParams, _position.collateral, 128, false)
        return badDebt;
    }

    /// RealizableBadDebt.healthyHasNoRealizableBadDebt: a healthy position has no realizable bad
    /// debt, for any number of collaterals. Certora's requires: prices fixed, every lltv <= WAD and
    /// every cursor < WAD (proved of created markets by CreatedMarkets.spec); lltv * maxLif <= WAD^2
    /// is proved here (LiqSpec.lltvTimesMaxLif), not assumed.
    /// @custom:requires LiqSpec.fixedPrices()
    /// @custom:requires forall uint256 k :: k < market.collateralParams.length ==> market.collateralParams[k].lltv <= WAD && market.collateralParams[k].liquidationCursor < WAD
    /// @custom:ensures !healthy || bad == 0
    function healthyHasNoRealizableBadDebt(Market memory market, bytes32 id, address borrower) public view returns (bool healthy, uint256 bad) {
        healthy = isHealthy(market, id, borrower);
        bad = realizableBadDebtOf(market, id, borrower);
        /// @custom:use LiqSpec.sumNonNeg(market.collateralParams, position[id][borrower].collateral, position[id][borrower].collateralBitmap, 128, true)
        return (healthy, bad);
    }

    /// Certora's MidnightWrapper.isHealthyNoBitmap: maxDebt summed over every collateral parameter,
    /// without the bitmap. With the prices fixed: healthy iff debt == 0 or debt <= the full sum, and
    /// a call with debt that returns had at most 128 collateral parameters (it read collateral[len - 1]).
    /// @custom:ensures LiqSpec.fixedPrices() ==> (result <==> (position[id][borrower].debt == 0 || LiqSpec.sum(market.collateralParams, position[id][borrower].collateral, type(uint128).max, market.collateralParams.length, false) >= position[id][borrower].debt))
    /// @custom:ensures position[id][borrower].debt > 0 ==> market.collateralParams.length <= 128
    function isHealthyNoBitmap(Market memory market, bytes32 id, address borrower) public view returns (bool) {
        Position storage _position = position[id][borrower];
        uint256 debt = _position.debt;
        uint256 maxDebt = 0;
        if (debt > 0) {
            uint256 len = market.collateralParams.length;
            /// @custom:reveal LiqSpec.sum(market.collateralParams, _position.collateral, type(uint128).max, len, false)
            uint256 i = len;
            /// @custom:invariant i <= len
            /// @custom:invariant i < len ==> len <= 128
            /// @custom:invariant LiqSpec.fixedPrices() ==> maxDebt + LiqSpec.sum(market.collateralParams, _position.collateral, type(uint128).max, i, false) == LiqSpec.sum(market.collateralParams, _position.collateral, type(uint128).max, len, false)
            /// @custom:decreases i
            while (i > 0) {
                i--;
                CollateralParams memory collateralParam = market.collateralParams[i];
                uint256 price = IOracle(collateralParam.oracle).price();
                /// @custom:assume LiqSpec.fixedPrices() ==> price == LiqSpec.priceOf(collateralParam.oracle)
                uint256 prevMax = maxDebt;
                maxDebt += _position.collateral[i]
                    .mulDivDown(price, ORACLE_PRICE_SCALE)
                    .mulDivDown(collateralParam.lltv, WAD);
                /// @custom:reveal LiqSpec.sum(market.collateralParams, _position.collateral, type(uint128).max, i + 1, false)
                /// @custom:use LiqSpec.bitOfFull(i)
                /// @custom:assert LiqSpec.fixedPrices() ==> maxDebt == prevMax + LiqSpec.term(market.collateralParams, _position.collateral, i, false)
                /// @custom:assert LiqSpec.fixedPrices() ==> LiqSpec.sum(market.collateralParams, _position.collateral, type(uint128).max, i + 1, false) == LiqSpec.sum(market.collateralParams, _position.collateral, type(uint128).max, i, false) + LiqSpec.term(market.collateralParams, _position.collateral, i, false)
                prevMax;
            }
            /// @custom:reveal LiqSpec.sum(market.collateralParams, _position.collateral, type(uint128).max, 0, false)
            len;
        }
        return maxDebt >= debt;
    }

    /// CollateralBitmap.isHealthyEquivalent, changed form: where both return, isHealthy and the
    /// bitmap-free isHealthyNoBitmap agree, for any number of collaterals (Certora: at most 3,
    /// loop_iter 3). Requires the prices fixed and a bit set exactly where the collateral is nonzero
    /// at every index (nonZeroCollateralsAreActivated, proved for every position and index by
    /// CollateralBitmapHarness; Certora requires its instances at 0, 1, 2). Certora's second claim,
    /// that isHealthyNoBitmap does not revert when isHealthy does not, is not ported: it calls the
    /// oracles of inactive collaterals, which may revert here (Certora's price summary never does).
    /// @custom:requires LiqSpec.fixedPrices()
    /// @custom:requires forall uint256 j :: j < 128 ==> (position[id][borrower].collateral[j] != 0 <==> LiqSpec.bitOf(position[id][borrower].collateralBitmap, j))
    /// @custom:ensures h1 == h2
    function isHealthyEquivalent(Market memory market, bytes32 id, address borrower) public view returns (bool h1, bool h2) {
        h1 = isHealthy(market, id, borrower);
        h2 = isHealthyNoBitmap(market, id, borrower);
        /// @custom:use LiqSpec.bitmapSumIsFullSum(market.collateralParams, position[id][borrower].collateral, position[id][borrower].collateralBitmap, position[id][borrower].debt > 0 ? market.collateralParams.length : 0)
        return (h1, h2);
    }
}
