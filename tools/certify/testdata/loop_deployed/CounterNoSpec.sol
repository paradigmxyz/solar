// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// lean/scripts/verify/Counter's code with its NatSpec removed: a loop function, two loop-free
// functions, two public getters and a constructor with a uint256 word (lane 264, E3 and E6).
contract Counter {
    uint256 public count;
    uint256 public limit;

    constructor(uint256 _limit) {
        limit = _limit;
    }

    function increment() external {
        count += 1;
    }

    function bump(uint256 n) external {
        require(count + n <= limit, "over");
        for (uint256 i = 0; i < n; i++) {
            count++;
        }
    }

    function max(uint256 a, uint256 b) public pure returns (uint256) {
        if (a >= b) return a;
        return b;
    }
}
