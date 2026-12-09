// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The code declares a function named `real`: `real(x)` in a spec calls it, and no rational is
// read into the proof by that name.

function real(uint256 x) pure returns (uint256) {
    return x + 1;
}

contract RealDeclared {
    // expect: postcondition
    /// @custom:ensures real(x) == x
    function bad_real(uint256 x) external pure returns (uint256) {
        return x;
    }

    /// @custom:ensures real(x) == x + 1
    function ok_real(uint256 x) external pure returns (uint256) {
        return x;
    }

    // A binder of type `real` is refused, which `real` may name.
    // expect: binder type `real` is not supported here
    /// @custom:ensures exists real y :: y * y == 2
    function bad_binder() external pure {}
}
