// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A public variable's getter reads it at any key from any state: a read hook on one refuses the
// file rather than leave the getter's reads unchecked.
contract PublicHook {
    /// @custom:read-requires bytes32 id :: created[id]
    mapping(bytes32 => uint256) public vals;
    mapping(bytes32 => bool) internal created;

    function create(bytes32 id) public {
        created[id] = true;
    }
}
