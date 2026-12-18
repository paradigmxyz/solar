// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The body assigns the parameter `a` through a tuple: the ensures still reads the argument.
contract C {
    uint256 n;
    /// @custom:ensures n == a + 1
    function f(uint256 a) external {
        (a, n) = (a + 1, a + 1);
    }
}
