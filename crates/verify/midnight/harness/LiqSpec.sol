// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

/// Spec-only functions of the liq area, loaded with @custom:spec-import (never compiled into
/// Midnight). Opaque functions without parameters are uninterpreted constants: a property proved for
/// them holds for every value, the way a rule's free variables do.
library LiqSpec {
    /// The market id of the tracked position.
    /// @custom:opaque
    function trackedId() internal pure returns (bytes32) {
        return bytes32(0);
    }

    /// The user of the tracked position.
    /// @custom:opaque
    function trackedUser() internal pure returns (address) {
        return address(0);
    }
}
