// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The body assigns a local that shadows the parameter `a` in an inner block, never `a` itself:
// the compiler resolves each assignment's `a` to the local, so the ensures' `a` is the argument.
// By name every assignment of an `a` counts, and the export refuses.
contract C {
    uint256 n;
    // name mode: an ensures reads parameter `a`, which the body assigns
    /// @custom:ensures n == a + 1
    function f(uint256 a) external {
        {
            uint256 a = 5;
            a = a + 1;
        }
        n = a + 1;
    }
}
