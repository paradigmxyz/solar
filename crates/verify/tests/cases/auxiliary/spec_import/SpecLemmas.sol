// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Lemmas that spec_import.sol's specs name without importing this file.
library SpecLemmas {
    /// @custom:opaque
    function twice(uint256 x) internal pure returns (uint256) {
        return 2 * x;
    }

    /// @custom:broadcast
    /// @custom:requires x < 2 ** 128
    /// @custom:ensures twice(x) == x + x
    function twiceIsSum(uint256 x) internal pure {
        /// @custom:reveal twice(x)
        return;
    }

    /// False, so never assumed.
    /// @custom:broadcast
    /// @custom:ensures twice(x) == x
    function twiceIsSelf(uint256 x) internal pure {
        /// @custom:reveal twice(x)
        return;
    }
}
