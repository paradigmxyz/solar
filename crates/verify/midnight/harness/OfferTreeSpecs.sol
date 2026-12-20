// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Market} from "../src/interfaces/IMidnight.sol";

library OfferTreeSpecs {
    /// HashLib.hashMarket's value, as an uninterpreted function of the market.
    /// @custom:opaque
    function marketHashOf(Market memory m) internal pure returns (bytes32) {
        return keccak256(abi.encode(m));
    }
}
