// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

library Rec {
    /// @custom:opaque
    function bad(uint256 n) internal pure returns (uint256) {
        return Rec.bad(n) == 0 ? 1 : 0;
    }

    /// @custom:opaque
    /// @custom:decreases n
    function sum(uint256 n) internal pure returns (uint256) {
        return n == 0 || n > 8 ? 0 : n + sum(n - 1);
    }
}
