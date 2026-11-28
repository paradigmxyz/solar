// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The converse of `const_short_bytes_ternary`: solar-verify refuses it, the literals differ.
contract C {
    bytes32 constant L = 0x0100000000000000000000000000000000000000000000000000000000000000;

    // expect: comparison of `bytes9` with `bytes32`: solar-verify right-pads the narrower
    /// @custom:requires a == 0x010000000000000000
    /// @custom:requires b == 0x010000000000000000
    /// @custom:ensures (flag ? a : b) != L
    function f(bytes9 a, bytes9 b, bool flag) external pure {}
}
