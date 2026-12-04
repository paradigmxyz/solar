// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A file loaded by `@custom:spec-import` is for specs only: code that names what it declares
// (here a call of its library, which solc would reject) is an error, and nothing in this file
// is verified.

/// @custom:spec-import ./auxiliary/spec_import/CodeLib.sol
contract SpecImportCode {
    /// @custom:ensures result == x
    function bad_code_call(uint256 x) public pure returns (uint256 result) {
        return CodeLib.id(x);
    }
}
