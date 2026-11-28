// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// Both fit u64, a literal at 03aefe33a: K right-pads to L there too.
contract C {
    bytes4 constant K = 0x01000000;
    bytes8 constant L = 0x0100000000000000;
    // expect: constant `K` of type `bytes4`, narrower than `bytes32`
    /// @custom:ensures K == L
    function f() external pure {}
}
