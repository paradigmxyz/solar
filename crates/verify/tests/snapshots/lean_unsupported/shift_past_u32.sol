// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    // expect: shift by 4294967296, past 2^32: solar-verify does not compute it
    /// @custom:ensures (int8(-1) << 4294967296) == -1
    function f() external pure {}
}
