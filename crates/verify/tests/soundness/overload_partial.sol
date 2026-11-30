// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// f(bytes) is proved and f(uint256) is not. The proved overload still needs evidence, and the
// oracle cannot pass it a bytes argument: the run must not pass.
contract OverloadPartial {
    /// @custom:ensures result == 1
    function f(uint256) external pure returns (uint256 result) {
        result = 0;
    }

    /// @custom:ensures result == b.length
    function f(bytes memory b) external pure returns (uint256 result) {
        result = b.length;
    }

    /// @custom:ensures result == x + 1
    function g(uint8 x) external pure returns (uint256 result) {
        result = uint256(x) + 1;
    }
}
