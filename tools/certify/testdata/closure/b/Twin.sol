// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

contract Twin {
    function two() external pure returns (uint256) {
        return 2;
    }
}

enum Kind {
    A,
    B,
    C
}
