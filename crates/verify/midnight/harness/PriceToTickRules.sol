// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {TickLib} from "../src/libraries/TickLib.sol";
import {TickToPriceRules} from "./TickToPriceRules.sol";

/// Certora's PriceToTick.spec. Certora summarizes tickToPrice by a ghost with two axioms
/// (monotone, 1e18 at MAX_TICK) and unrolls the binary search 14 times; here priceToTick's
/// code runs with its loop proved for any number of iterations (invariants in specs/Math.spec),
/// tickToPrice runs through its proved contract, and the two axioms are proved lemmas over
/// tickToPrice's spec application (tickToPriceMonoB, and a call at MAX_TICK), which every returning
/// call equals.
/// @custom:broadcast-use TickToPriceRules.tickToPriceMonoB
library PriceToTickRules {
    function priceToTickIsMonotonic(uint256 price1, uint256 price2, uint256 spacing) internal pure {
        // tickToPrice(MAX_TICK) == 1e18 through the call it links to (Certora: a ghost axiom).
        TickLib.tickToPrice(6744);
        uint256 tick1 = TickLib.priceToTick(price1, spacing);
        uint256 tick2 = TickLib.priceToTick(price2, spacing);
        if (price1 < price2) {
                        /// @custom:use TickToPriceRules.multGap(tick1, tick2, spacing)
            /// @custom:assert tick1 <= tick2
            tick1;
        }
    }

    /// @custom:requires price <= 10 ** 18
    function priceToTickReturnsATickWithGreaterThanOrEqualPrice(uint256 price, uint256 spacing) internal pure {
        // tickToPrice(MAX_TICK) == 1e18 through the call it links to (Certora: a ghost axiom).
        TickLib.tickToPrice(6744);
        uint256 tick = TickLib.priceToTick(price, spacing);
                uint256 p = TickToPriceRules.tickToPriceOf(tick);
        /// @custom:assert p >= price
    }

    function priceToTickReturnsLowestMultipleOfSpacing(uint256 price, uint256 spacing) internal pure {
        // tickToPrice(MAX_TICK) == 1e18 through the call it links to (Certora: a ghost axiom).
        TickLib.tickToPrice(6744);
        uint256 tick = TickLib.priceToTick(price, spacing);
        if (tick > 0) {
            /// Certora's assert_uint256(tick - spacing).
            /// @custom:assert tick >= spacing
            uint256 p = TickToPriceRules.tickToPriceOf(tick - spacing);
            /// @custom:assert p < price
        }
    }

    /// @custom:requires spacing > 0
    /// @custom:requires tick % spacing == 0
    function priceToTickRoundTrip(uint256 tick, uint256 spacing) internal pure {
        // tickToPrice(MAX_TICK) == 1e18 through the call it links to (Certora: a ghost axiom).
        TickLib.tickToPrice(6744);
        uint256 price = TickToPriceRules.tickToPriceOf(tick);
        uint256 recoveredTick = TickLib.priceToTick(price, spacing);
                /// @custom:use TickToPriceRules.multGap(recoveredTick, tick, spacing)
        uint256 p = TickToPriceRules.tickToPriceOf(recoveredTick);
        /// @custom:assert recoveredTick <= tick
        /// @custom:assert p == price
    }
}
