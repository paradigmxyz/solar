// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A spec-only file may not have a using directive, which would change what code's member calls
// run: nothing in this file is verified.

/// @custom:spec-import ./auxiliary/spec_import/GlobalUsing.sol
contract C {
    uint256[] xs;

    /// @custom:requires xs.length == 0
    /// @custom:ensures result == 2
    function bad_pop() external returns (uint256 result) {
        xs.push(1);
        xs.push(2);
        xs.pop();
        return xs.length;
    }
}
