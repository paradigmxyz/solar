// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// solar-verify right-pads `a` to compare it with `b`, so the ensures holds there; the spec
// language compares the two values as they are, which differ.
contract C {
    // expect: comparison of `bytes4` with `bytes8`: solar-verify right-pads the narrower one
    /// @custom:requires a == 0x01000000
    /// @custom:requires b == 0x0100000000000000
    /// @custom:ensures a == b
    function f(bytes4 a, bytes8 b) external pure {}
}
