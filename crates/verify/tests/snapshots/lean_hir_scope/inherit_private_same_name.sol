// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// A base's private variable and the derived contract's share the name `x`: the base's spec means
// its own `x`, which the compiler resolves in `Base`, so `Derived`'s export reads it at its
// declaration's slot (slot 0), not the derived contract's (slot 1).
contract Base {
    uint256 private x;
    // name mode: `x` names more than one state variable in `Derived`'s hierarchy
    /// @custom:ensures x == v
    function setBase(uint256 v) external { x = v; }
}
contract Derived is Base {
    uint256 public x;
}
