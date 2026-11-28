// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    // expect: keccak256 of abi.encodePacked (only abi.encode's words are): not exported
    /// @custom:ensures r == keccak256(abi.encodePacked(x))
    function f(uint256 x) external pure returns (bytes32 r) {
        r = keccak256(abi.encodePacked(x));
    }
}
