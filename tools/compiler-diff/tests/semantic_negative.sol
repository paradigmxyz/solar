// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.0;

contract C {
    uint256 public value;

    function add(uint256 a, uint256 b) external pure returns (uint256) {
        return a + b;
    }

    function set(uint256 v) external {
        value = v;
    }
}
// ----
// add(uint256,uint256): 1, 2 -> 3
// set(uint256): 7 ->
// value() -> 7
