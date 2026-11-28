// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    uint256 v;
    // expect: constructor `@custom:ensures v == old(v) + 1` not exported: `old` reads the state before deployment, which no observable shows
    /// @custom:ensures v == old(v) + 1
    constructor() {
        v = 1;
    }
}
