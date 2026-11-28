// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The arguments range over every value as a quantifier's binders do.
contract C {
    // expect: keccak256 outside a whole side of an equation an ensures states
    /// @custom:ensures keccak256(abi.encode(a, b)) == keccak256(abi.encode(c, d)) ==> (a == c && b == d)
    function f(uint256 a, uint256 b, uint256 c, uint256 d) external pure {}
}
