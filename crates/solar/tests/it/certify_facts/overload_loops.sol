// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Overloads share the label `Overload.f`: the interface's definitions, whose spans hold the
// loops, tell them apart, and the loop in the internal `g` is in none.
contract Overload {
    function f(uint256 n) external pure returns (uint256 s) {
        for (uint256 i = 0; i < n; i++) {
            s += i;
        }
    }

    function f(uint256 n, uint256 m) external pure returns (uint256 s) {
        for (uint256 i = 0; i < n; i++) {
            s += m;
        }
        s += g(m);
    }

    function g(uint256 m) internal pure returns (uint256 s) {
        while (s < m) {
            s++;
        }
    }
}
