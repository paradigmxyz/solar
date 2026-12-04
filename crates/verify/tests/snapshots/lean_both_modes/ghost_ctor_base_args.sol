// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The inheritance list's argument runs `init`, which updates `h`, before C2's constructor: the
// constructor's transition is refused. (solc and the compiler reject `init` there, so this runs
// without the compiler's names in both modes.)
/// @custom:ghost uint256 h
contract B2 {
    uint256 y;
    constructor(uint256 v) {
        y = v;
    }
}

contract C2 is B2(init()) {
    /// @custom:ensures y == 1
    constructor() {
        /// @custom:ghost h = h + 1
        y = 1;
    }

    function init() internal returns (uint256) {
        /// @custom:ghost h = 2
        return 0;
    }
}
