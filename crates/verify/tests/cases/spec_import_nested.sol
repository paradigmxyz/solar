// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Code may not name what a spec-only file declares, a struct nested in its library included:
// nothing in this file is verified.

/// @custom:spec-import ./auxiliary/spec_import/SpecNested.sol
contract C {
    /// @custom:ensures result == h.x
    function bad_nested_struct(Hidden memory h) external pure returns (uint256 result) {
        return h.x;
    }
}
