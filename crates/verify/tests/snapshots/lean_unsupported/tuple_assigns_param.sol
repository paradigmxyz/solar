// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The body assigns the parameter `a` through a tuple: the ensures would read its final value,
// which no observable shows, not the argument.
contract C {
    uint256 n;
    // expect: an ensures reads parameter `a`, which the body assigns
    /// @custom:ensures n == a
    function f(uint256 a) external {
        (a, n) = (a + 1, a + 1);
    }
}
