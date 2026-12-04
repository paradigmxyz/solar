// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    function g(uint256 a) public pure returns (uint256) {
        uint256 x = a;
        x <<= 1;
        return x;
    }

    // expect: body of spec function `g` not exported: a compound assignment of that operator
    /// @custom:ensures g(a) == g(a)
    function f(uint256 a) external pure {}
}
