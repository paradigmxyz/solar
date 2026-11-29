// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// keccak256 of a constant byte string is that constant, in code and in specs alike.
bytes32 constant OK = keccak256("ok");
uint256 constant SLOT = uint256(keccak256("some.slot"));

interface ICb {
    /// @custom:ensures result != OK
    function cb(uint256 x) external returns (bytes32);
}

contract HashConst {
    /// @custom:ensures false
    function ok_never_ok(address c) external {
        require(ICb(c).cb(1) == OK);
    }

    /// @custom:ensures result == SLOT
    function ok_same_slot() external pure returns (uint256 result) {
        return uint256(keccak256("some.slot"));
    }

    /// @custom:ensures result == 0x4cc6b2ce7a1d8d2bb5a8ac8cdbe0eab2d3a0a6ba4c7dcd1f4e0c6eb5a3d8e5b9
    function bad_value() external pure returns (bytes32 result) {
        return OK;
    }

    /// @custom:ensures result != OK
    function bad_distinct() external pure returns (bytes32 result) {
        return keccak256("ok");
    }
}
