// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The derived contract's spec names its own `x`, which a base's private variable also names: the
// compiler resolves it in `Derived`, where the base's private `x` is not visible, so it reads
// slot 1.
contract Base {
    uint256 private x;
    function setBase(uint256 v) external { x = v; }
}
contract Derived is Base {
    uint256 public x;
    // name mode: `x` names more than one state variable in `Derived`'s hierarchy
    /// @custom:ensures x == v
    function set(uint256 v) external { x = v; }
}
