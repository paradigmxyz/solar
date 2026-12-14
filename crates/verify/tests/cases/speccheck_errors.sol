// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// --spec-check regression test:
// 1. Declarations inside push/pop samples must not cause Z3 errors on subsequent samples.
// 2. Postconditions that evaluate to undetermined (None) on all returned samples must be
//    reported as not tested, never silently counted as held.
library SpecCheckHelpers {
    function doubleVal(uint256 x) internal pure returns (uint256) {
        return x * 2;
    }

    /// @custom:trusted
    /// @custom:requires x < type(uint256).max / 2
    /// @custom:ensures result == doubleVal(x)
    function ok_spec_fn_call(uint256 x) internal pure returns (uint256) {
        return x + x;
    }

    /// @custom:trusted
    /// @custom:requires x < type(uint256).max / 2
    /// @custom:ensures result == doubleVal(x)
    function bad_spec_fn_call(uint256 x) internal pure returns (uint256) {
        return x + x + 1;
    }

    /// @custom:trusted
    /// @custom:ensures result == keccak256(abi.encodePacked(bytes2(0x1902), a, b))
    function undetermined_wrong_hash(bytes32 a, bytes32 b) internal pure returns (bytes32) {
        return keccak256(abi.encodePacked(bytes2(0x1901), a, b));
    }
}
