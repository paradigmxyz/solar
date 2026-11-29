// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {MidnightSum} from "./LiqSum.sol";
import {Market} from "../src/interfaces/IMidnight.sol";
import {WAD} from "../src/libraries/ConstantsLib.sol";

/// Non-vacuity of MidnightSum (alt/liq-sum.spec, run with --only MidnightSumWrong.<fn>; not in
/// targets.txt): each of healthyHasNoRealizableBadDebt's assumptions dropped in turn, and a claim
/// one unit too strong. Each must fail.
/// @custom:spec-import ./LiqSpec.sol
contract MidnightSumWrong is MidnightSum {
    /// Prices not fixed between isHealthy and the bad-debt loop.
    /// @custom:requires forall uint256 k :: k < market.collateralParams.length ==> market.collateralParams[k].lltv <= WAD && market.collateralParams[k].liquidationCursor < WAD
    /// @custom:ensures !healthy || bad == 0
    function wrongNoFixedPrices(Market memory market, bytes32 id, address borrower) public view returns (bool healthy, uint256 bad) {
        healthy = isHealthy(market, id, borrower);
        bad = realizableBadDebtOf(market, id, borrower);
    }

    /// Debt at most maxDebt + 1 instead of healthy.
    /// @custom:requires LiqSpec.fixedPrices()
    /// @custom:requires forall uint256 k :: k < market.collateralParams.length ==> market.collateralParams[k].lltv <= WAD && market.collateralParams[k].liquidationCursor < WAD
    /// @custom:requires position[id][borrower].debt <= LiqSpec.sum(market.collateralParams, position[id][borrower].collateral, position[id][borrower].collateralBitmap, 128, false) + 1
    /// @custom:ensures bad == 0
    function wrongAlmostHealthy(Market memory market, bytes32 id, address borrower) public view returns (uint256 bad) {
        bad = realizableBadDebtOf(market, id, borrower);
        /// @custom:use LiqSpec.sumNonNeg(market.collateralParams, position[id][borrower].collateral, position[id][borrower].collateralBitmap, 128, true)
        return bad;
    }
}
