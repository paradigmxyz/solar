// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    // expect: bit operator on an operand whose type the export cannot tell
    /// @custom:ensures ((c ? x : y) & 1) <= 1
    function f(bool c, int8 x, int8 y) external pure {}
}
