// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// keccak256 of a constant byte string is that constant, in code and in specs alike.
bytes32 constant OK = keccak256("ok");
bytes constant OK_BYTES = "ok";
uint256 constant SLOT = uint256(keccak256("some.slot"));

library HashScope {
    bytes constant P = "library";
    bytes constant Q = P;
}

interface ICb {
    /// @custom:ensures result != OK
    function cb(uint256 x) external returns (bytes32);
}

contract HashConst {
    bytes constant P = "caller";

    /// @custom:ensures false
    function ok_never_ok(address c) external {
        require(ICb(c).cb(1) == OK);
    }

    /// @custom:ensures result == SLOT
    function ok_same_slot() external pure returns (uint256 result) {
        return uint256(keccak256("some.slot"));
    }

    // a constant holding the bytes hashes as they do
    /// @custom:ensures result == OK
    function ok_const_held() external pure returns (bytes32 result) {
        return keccak256(OK_BYTES);
    }

    /// @custom:ensures result == 0x4cc6b2ce7a1d8d2bb5a8ac8cdbe0eab2d3a0a6ba4c7dcd1f4e0c6eb5a3d8e5b9
    function bad_value() external pure returns (bytes32 result) {
        return OK;
    }

    /// @custom:ensures result != OK
    function bad_distinct() external pure returns (bytes32 result) {
        return keccak256("ok");
    }

    // an alias names what it names where it is declared.
    /// @custom:ensures result == keccak256("library")
    function ok_alias_scope() external pure returns (bytes32 result) {
        return keccak256(HashScope.Q);
    }

    /// @custom:ensures result == keccak256("caller")
    function bad_alias_scope() external pure returns (bytes32 result) {
        return keccak256(HashScope.Q);
    }
}
