// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
/// @custom:ghost uint256 g
contract B1 {
    uint256 x;
    constructor() {
        /// @custom:ghost g = 2
        x = 2;
    }
}

// B1's constructor is the only ghost writer: C1's constructor transition is refused.
contract C1 is B1 {
    /// @custom:ensures x == 2
    constructor() {}
}
