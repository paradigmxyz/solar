// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {IMidnight, Offer} from "../src/interfaces/IMidnight.sol";
import {UtilsLib} from "../src/libraries/UtilsLib.sol";
import {TickLib} from "../src/libraries/TickLib.sol";
import {WAD} from "../src/libraries/ConstantsLib.sol";
import {TakeAmountsLib} from "../src/periphery/libraries/TakeAmountsLib.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// Certora's TakeAmountsLibInvertibility.spec. Certora runs take() after the library and assumes
/// (DISPATCHER) that the library's call midnight.settlementFee(...) answers what take computes.
/// Here the rule is split: each function below runs the library, reads the same settlement fee
/// through the same view call (a view call answers as a function of its target, arguments and
/// state), and replays take's price and asset computation (Midnight.take, lines 347-353) on the
/// units the library returned. That the replay is take's computation is Midnight.take's own
/// code; see PORT.md.
/// @custom:broadcast-use MulDivLemmas.MulDivDef
contract TakeAmountsRules {
    /// d(u(t * W / p) * p / W) == t: rounding up the units and down the assets gives t back.
    /// @custom:requires 0 < p && p <= 10 ** 18
    /// @custom:requires t * 10 ** 18 + (p - 1) <= type(uint256).max
    /// @custom:requires UtilsLib.mulDivUp(t, 10 ** 18, p) * p <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivDown(UtilsLib.mulDivUp(t, 10 ** 18, p), p, 10 ** 18) == t
    function invUpThenDown(uint256 t, uint256 p) internal pure {
        /// @custom:assert UtilsLib.mulDivUp(t, 10 ** 18, p) * p >= t * 10 ** 18
        /// @custom:assert UtilsLib.mulDivUp(t, 10 ** 18, p) * p < t * 10 ** 18 + p
        t;
    }

    /// u(d(t * W / p) * p / W) == t: rounding down the units and up the assets gives t back.
    /// @custom:requires 0 < p && p <= 10 ** 18
    /// @custom:requires t * 10 ** 18 <= type(uint256).max
    /// @custom:requires UtilsLib.mulDivDown(t, 10 ** 18, p) * p + (10 ** 18 - 1) <= type(uint256).max
    /// @custom:ensures UtilsLib.mulDivUp(UtilsLib.mulDivDown(t, 10 ** 18, p), p, 10 ** 18) == t
    function invDownThenUp(uint256 t, uint256 p) internal pure {
        /// @custom:assert UtilsLib.mulDivDown(t, 10 ** 18, p) * p <= t * 10 ** 18
        /// @custom:assert UtilsLib.mulDivDown(t, 10 ** 18, p) * p > t * 10 ** 18 - p
        t;
    }

    function buyerAssetsReachable(address midnight, bytes32 id, Offer memory offer, uint256 targetBuyerAssets)
        internal
        view
    {
        uint256 units = TakeAmountsLib.buyerAssetsToUnits(midnight, id, offer, targetBuyerAssets);
        uint256 offerPrice = TickLib.tickToPrice(offer.tick);
        uint256 fee = IMidnight(midnight).settlementFee(id, UtilsLib.zeroFloorSub(offer.market.maturity, block.timestamp));
        uint256 sellerPrice = offer.buy ? offerPrice - fee : offerPrice;
        uint256 buyerPrice = sellerPrice + fee;
        if (offer.buy) {
            uint256 buyerAssets = UtilsLib.mulDivDown(units, buyerPrice, WAD);
            /// @custom:assert units == UtilsLib.mulDivUp(targetBuyerAssets, 10 ** 18, buyerPrice)
            /// @custom:use invUpThenDown(targetBuyerAssets, buyerPrice)
            /// @custom:assert buyerAssets == targetBuyerAssets
            units;
        } else {
            uint256 buyerAssets = UtilsLib.mulDivUp(units, buyerPrice, WAD);
            /// @custom:assert units == UtilsLib.mulDivDown(targetBuyerAssets, 10 ** 18, buyerPrice)
            /// @custom:use invDownThenUp(targetBuyerAssets, buyerPrice)
            /// @custom:assert buyerAssets == targetBuyerAssets
            units;
        }
    }

    function sellerAssetsReachable(address midnight, bytes32 id, Offer memory offer, uint256 targetSellerAssets)
        internal
        view
    {
        uint256 units = TakeAmountsLib.sellerAssetsToUnits(midnight, id, offer, targetSellerAssets);
        uint256 offerPrice = TickLib.tickToPrice(offer.tick);
        uint256 fee = IMidnight(midnight).settlementFee(id, UtilsLib.zeroFloorSub(offer.market.maturity, block.timestamp));
        uint256 sellerPrice = offer.buy ? offerPrice - fee : offerPrice;
        if (offer.buy) {
            uint256 sellerAssets = UtilsLib.mulDivDown(units, sellerPrice, WAD);
            /// @custom:use invUpThenDown(targetSellerAssets, sellerPrice)
            /// @custom:assert sellerAssets == targetSellerAssets
            units;
        } else {
            uint256 sellerAssets = UtilsLib.mulDivUp(units, sellerPrice, WAD);
            /// @custom:use invDownThenUp(targetSellerAssets, sellerPrice)
            /// @custom:assert sellerAssets == targetSellerAssets
            units;
        }
    }
}
