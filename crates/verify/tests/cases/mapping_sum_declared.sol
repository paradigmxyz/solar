// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The code declares a function named `sum`: `sum(..)` in a spec calls it, and no sum of a mapping
// is read into the proof by that name.

function sum(uint256 a, uint256 b) pure returns (uint256) {
    return a + b;
}

contract SumDeclared {
    mapping(address => uint256) internal balanceOf;

    /// @custom:ensures result == sum(x, 1)
    function ok_sum(uint256 x) external pure returns (uint256 result) {
        result = x + 1;
    }

    // expect: postcondition
    /// @custom:ensures result == sum(x, x)
    function bad_sum(uint256 x) external pure returns (uint256 result) {
        result = x + 1;
    }

    // `sum(balanceOf)` calls the declared function, which takes no mapping.
    // expect: unsupported
    /// @custom:ensures sum(balanceOf) == 0
    function bad_mapping() external view {}
}
