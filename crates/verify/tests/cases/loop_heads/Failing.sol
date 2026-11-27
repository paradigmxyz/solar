// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

contract Failing {
    /// @custom:ensures result == n
    function count(uint256 n) public pure returns (uint256 result) {
        uint256 i = 0;
        /// @custom:invariant i <= n
        /// @custom:decreases n - i
        while (i < n) {
            i++;
        }
        result = i;
    }

    function bad(uint256 x) public pure {
        /// @custom:assert x > 0
        x = x;
    }
}
