// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    function same(uint256 x, uint256 y) public pure returns (bool) {
        return keccak256(abi.encode(x)) == keccak256(abi.encode(y));
    }
    // expect: keccak256 outside a whole side of an equation an ensures states
    /// @custom:ensures same(a, b) ==> a == b
    function f(uint256 a, uint256 b) external pure {}
}
