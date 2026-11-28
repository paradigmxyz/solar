// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The body assigns a local that shadows the parameter `a` in an inner block, never `a` itself:
// the ensures' `a` is the argument, in both modes.
contract C {
    uint256 n;
    /// @custom:ensures n == a + 1
    function f(uint256 a) external {
        {
            uint256 a = 5;
            a = a + 1;
        }
        n = a + 1;
    }
}
