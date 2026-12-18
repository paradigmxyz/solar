// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A read hook's condition is evaluated at every read, so it must have no effect: one that writes
// real state or a ghost is no erasable ghost code, and nothing in the file is verified.
contract HookEffect {
    /// @custom:read-requires (allowed = true)
    uint256 internal secret;
    bool internal allowed;

    function setAllowed(bool b) external {
        allowed = b;
    }

    /// @custom:ensures allowed
    function readMutatesProof() external view returns (uint256) {
        return secret;
    }
}

/// @custom:ghost bool seen
contract HookEffectGhost {
    /// @custom:read-requires (seen = true)
    uint256 internal secret;

    /// @custom:ensures seen
    function readMutatesGhost() external view returns (uint256) {
        return secret;
    }
}
