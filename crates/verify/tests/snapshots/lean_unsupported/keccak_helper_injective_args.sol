// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    function h(uint256 x) public pure returns (bytes32) {
        return keccak256(abi.encode(x));
    }
    // expect: spec function `h` is a keccak256 term: keccak256 outside a whole side of an equation
    /// @custom:ensures h(a) == h(b) || a != b
    function f(uint256 a, uint256 b) external pure {}
}
