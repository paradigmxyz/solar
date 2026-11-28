// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// Both fit u64, a literal at 03aefe33a: K right-pads to L there too.
contract C {
    bytes4 constant K = 0x01000000;
    bytes8 constant L = 0x0100000000000000;
    // expect: comparison of `bytes4` with `bytes8`: solar-verify right-pads the narrower one
    /// @custom:ensures K == L
    function f() external pure {}
}
