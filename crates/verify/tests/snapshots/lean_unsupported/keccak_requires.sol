// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    // expect: keccak256 outside a whole side of an equation an ensures states
    /// @custom:requires keccak256(abi.encode(a)) == keccak256(abi.encode(b))
    /// @custom:ensures a == b
    function f(uint256 a, uint256 b) external pure {}
}
