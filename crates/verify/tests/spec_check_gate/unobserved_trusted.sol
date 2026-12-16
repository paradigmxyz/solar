// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The ensures relates a nested mapping entry, which the harness does not observe, to its old value.
// The entry after the call is unknown, not the entry before: the ensures is undecided, never
// violated, so the check has no evidence and must not pass.
contract UnobservedTrusted {
    mapping(address => mapping(address => uint256)) nested;

    /// @custom:trusted
    /// @custom:ensures nested[msg.sender][a] == old(nested[msg.sender][a]) + 1
    function bump(address a) public {
        nested[msg.sender][a] += 1;
    }
}
