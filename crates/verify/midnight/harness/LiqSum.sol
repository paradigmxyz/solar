// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {Market, CollateralParams, Position} from "../src/interfaces/IMidnight.sol";
import {IOracle} from "../src/interfaces/IOracle.sol";
import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {ORACLE_PRICE_SCALE, WAD, maxLif} from "../src/libraries/ConstantsLib.sol";

/// Bitmap-sum rules of the liq area (alt/liq-sum.spec), over LiqSpec's sums.
/// @custom:spec-import ./LiqSpec.sol
contract MidnightSum is Midnight {
    using UtilsLib for uint256;
    using UtilsLib for uint128;

    /// Certora's MidnightWrapper.realizableBadDebt, verbatim: the bad-debt loop of liquidate.
    /// It equals debt minus the up-rounded sum (floored at 0); its maxDebt sum is at most that sum.
    function realizableBadDebtOf(Market memory market, bytes32 id, address borrower) public view returns (uint256) {
        Position storage _position = position[id][borrower];
        uint256 badDebt = _position.debt;
        uint128 _collateralBitmap = _position.collateralBitmap;
        /// @custom:invariant LiqSpec.fixedPrices() ==> LiqSpec.sumUp(market.collateralParams, _position.collateral, _collateralBitmap) <= LiqSpec.sumUp(market.collateralParams, _position.collateral, _position.collateralBitmap)
        /// @custom:invariant LiqSpec.fixedPrices() ==> badDebt == (_position.debt > LiqSpec.sumUp(market.collateralParams, _position.collateral, _position.collateralBitmap) - LiqSpec.sumUp(market.collateralParams, _position.collateral, _collateralBitmap) ? _position.debt - (LiqSpec.sumUp(market.collateralParams, _position.collateral, _position.collateralBitmap) - LiqSpec.sumUp(market.collateralParams, _position.collateral, _collateralBitmap)) : 0)
        /// @custom:invariant LiqSpec.fixedPrices() && (forall uint256 k :: k < market.collateralParams.length ==> market.collateralParams[k].lltv <= WAD && market.collateralParams[k].liquidationCursor < WAD) ==> LiqSpec.sumDown(market.collateralParams, _position.collateral, _position.collateralBitmap) - LiqSpec.sumDown(market.collateralParams, _position.collateral, _collateralBitmap) <= LiqSpec.sumUp(market.collateralParams, _position.collateral, _position.collateralBitmap) - LiqSpec.sumUp(market.collateralParams, _position.collateral, _collateralBitmap)
        while (_collateralBitmap != 0) {
            /// @custom:reveal LiqSpec.sumUp(market.collateralParams, _position.collateral, _collateralBitmap)
            /// @custom:reveal LiqSpec.sumDown(market.collateralParams, _position.collateral, _collateralBitmap)
            uint256 i = UtilsLib.msb(_collateralBitmap);
            /// @custom:assert i == LiqSpec.msbOf(_collateralBitmap)
            CollateralParams memory _collateralParam = market.collateralParams[i];
            uint256 price = IOracle(_collateralParam.oracle).price();
            /// @custom:assume LiqSpec.fixedPrices() ==> price == LiqSpec.priceOf(_collateralParam.oracle)
            uint256 _collateral = _position.collateral[i];
            badDebt = badDebt.zeroFloorSub(
                _collateral.mulDivUp(price, ORACLE_PRICE_SCALE)
                    .mulDivUp(WAD, maxLif(_collateralParam.lltv, _collateralParam.liquidationCursor))
            );
            /// @custom:use LiqSpec.termLeIf(_collateral, price, _collateralParam.lltv, _collateralParam.liquidationCursor)
            uint128 prev = _collateralBitmap;
            _collateralBitmap = _collateralBitmap.clearBit(i);
            /// @custom:assert _collateralBitmap == prev - (1 << i)
        }
        /// @custom:reveal LiqSpec.sumUp(market.collateralParams, _position.collateral, 0)
        /// @custom:reveal LiqSpec.sumDown(market.collateralParams, _position.collateral, 0)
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
    }
}
