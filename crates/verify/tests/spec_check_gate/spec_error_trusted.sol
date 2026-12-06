// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// ok's spec is checked; bad's does not parse. Checking only ok would hide bad: the run must fail.
contract SpecError {
    /// @custom:trusted
    /// @custom:ensures result == x
    function ok(uint8 x) public pure returns (uint256 result) {
        result = x;
    }

    /// @custom:trusted
    /// @custom:ensures result ==
    function bad(uint8 x) public pure returns (uint256 result) {
        result = x;
    }
}
