// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

contract Twin {
    function one() external pure returns (uint256) {
        return 1;
    }
}

enum Kind {
    A,
    B
}
