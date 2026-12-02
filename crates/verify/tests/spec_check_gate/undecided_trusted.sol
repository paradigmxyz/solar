// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The ensures reads a nested mapping, which the harness does not observe: every sample returns,
// and the solver decides the ensures in none of them. Returns without a decided postcondition
// test nothing, so the check must not pass.
contract UndecidedTrusted {
    mapping(address => mapping(address => uint256)) nested;

    /// @custom:trusted
    /// @custom:ensures nested[msg.sender][a] >= 1
    function bump(address a) public {
        nested[msg.sender][a] += 1;
    }
}
