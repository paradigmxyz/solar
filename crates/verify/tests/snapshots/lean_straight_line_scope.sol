// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// A helper a straight-line spec function calls sees its own parameters only: `id`'s `x` is its
// parameter, never `outer`'s local `x`, in both modes, whichever helper is exported first.
contract C {
    function id(uint256 x) public pure returns (uint256) {
        return x;
    }

    function twice(uint256 x) public pure returns (uint256) {
        uint256 y = x + x;
        return y;
    }

    function outer(uint256 a) public pure returns (uint256) {
        uint256 x = 7;
        uint256 y = 3;
        return id(a) + twice(a) + x + y;
    }

    /// @custom:ensures r == outer(a)
    function f(uint256 a) external pure returns (uint256 r) {
        r = a + a + a + 10;
    }
}
