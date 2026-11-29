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
}
