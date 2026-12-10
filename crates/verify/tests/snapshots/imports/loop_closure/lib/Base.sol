// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

contract Base {
    uint128 internal count;
    uint128 internal limit;

    function tick(uint256 n) public {
        for (uint256 i = 0; i < n; i++) {
            count = count + 1;
        }
    }
}
