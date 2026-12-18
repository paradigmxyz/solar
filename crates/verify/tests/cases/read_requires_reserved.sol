// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A quantifier the spec parser writes as `__q0(..)` is not the user's to name.
/// @custom:ghost bool g
contract Reserved {
    /// @custom:read-requires __q0(g)
    uint256 s;

    function read() external view returns (uint256) {
        return s;
    }
}
