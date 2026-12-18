// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Two functions that each call themselves with a measure and also reach each other are refused:
// a measure covers only a function's own applications, not the cycle through the other one.
library M {
    /// @custom:opaque
    /// @custom:decreases n
    function f(uint256 n) internal pure returns (uint256) {
        return n == 0 ? g(0) : f(n - 1);
    }

    /// @custom:opaque
    /// @custom:decreases n
    function g(uint256 n) internal pure returns (uint256) {
        return n == 0 ? (f(0) == 0 ? 1 : 0) : g(n - 1);
    }
}

contract RevealMutual {
    // expect: mutual recursion is not supported
    function bad_mutual(uint256 n) public pure {
        /// @custom:reveal M.f(0)
        /// @custom:reveal M.g(0)
        /// @custom:assert 1 == 2
        n;
    }
}
