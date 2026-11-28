// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A counted loop in the only entry point, and a constructor with a uint256 word: the loop final
// over the deployed contract (lane 264, E6).
contract BumpCtor {
    uint256 count;
    uint256 limit;

    constructor(uint256 n) {
        limit = n;
    }

    function bump(uint256 k) external {
        require(count + k <= limit, "over");
        for (uint256 i = 0; i < k; i++) {
            count++;
        }
    }
}
