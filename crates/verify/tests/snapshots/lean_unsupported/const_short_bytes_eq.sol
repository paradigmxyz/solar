// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// solar-verify right-pads K to compare it with L, so they are equal: their literals are not.
contract C {
    bytes9 constant K = 0x010000000000000000;
    bytes32 constant L = 0x0100000000000000000000000000000000000000000000000000000000000000;
    // expect: constant `K` of type `bytes9`, narrower than `bytes32`
    /// @custom:ensures K == L
    function f() external pure {}
}
