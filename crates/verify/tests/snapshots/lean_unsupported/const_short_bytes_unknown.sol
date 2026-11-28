// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// Branches of two widths leave the ternary's width unknown to the export: refused against
// any `bytesN`.
contract C {
    bytes32 constant L = 0x0100000000000000000000000000000000000000000000000000000000000000;

    // expect: comparison of `bytes32` with a value whose type the export cannot tell
    /// @custom:ensures (flag ? a : b) == L ==> true
    function f(bytes4 a, bytes8 b, bool flag) external pure {}
}
