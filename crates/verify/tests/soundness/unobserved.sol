// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The harness writes and reads flat mappings but not nested ones. A spec over a nested entry
// after the call is undetermined, never decided by equating the entry before and after.
contract Unobserved {
    mapping(address => mapping(address => uint256)) nested;
    mapping(address => uint256) flat;

    /// @custom:ensures nested[msg.sender][a] == old(nested[msg.sender][a]) + 1
    function ok_nested(address a) external {
        nested[msg.sender][a] += 1;
    }

    /// @custom:ensures flat[a] == old(flat[a]) + 2
    function bad_flat(address a) external {
        flat[a] += 1;
    }
}
