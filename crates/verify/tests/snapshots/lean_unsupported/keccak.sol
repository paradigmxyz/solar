// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    uint256 x;
    // expect: keccak256 of other than abi.encode(..): not exported
    /// @custom:ensures keccak256(bytes.concat("abc")) != 0
    function f() external {}
}
