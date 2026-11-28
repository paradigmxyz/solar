// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The converse: solar-verify refuses K != L, while the literals differ.
contract C {
    bytes9 constant K = 0x010000000000000000;
    bytes32 constant L = 0x0100000000000000000000000000000000000000000000000000000000000000;
    // expect: constant `K` of type `bytes9`, narrower than `bytes32`
    /// @custom:ensures K != L
    function f() external pure {}
}
