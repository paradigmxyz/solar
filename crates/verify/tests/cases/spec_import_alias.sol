// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A name a spec-only file's import binds (here the alias abi) is spec-only too: code that names
// it, even meaning the global, is not verified, since the alias would change what it means.

/// @custom:spec-import ./auxiliary/spec_import/SpecAbiAlias.sol
contract C {
    /// @custom:ensures result == 0
    function bad_alias_abi(uint256 x) external pure returns (uint256 result) {
        bytes memory b = abi.encode(x);
        return b.length;
    }
}
