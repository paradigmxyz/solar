// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// bump is proved, but its ensures reads a nested mapping the oracle cannot observe: every sample
// returns, and the solver decides the ensures in none of them. Returns without a decided
// postcondition are no evidence, so the run must not pass. g is exercised.
contract Undecided {
    mapping(address => mapping(address => uint256)) nested;

    /// @custom:ensures nested[msg.sender][a] == old(nested[msg.sender][a]) + 1
    function bump(address a) external {
        nested[msg.sender][a] += 1;
    }

    /// @custom:ensures result == x + 1
    function g(uint8 x) external pure returns (uint256 result) {
        result = uint256(x) + 1;
    }
}
