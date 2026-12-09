// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// A base's spec function and contract invariant read the base's private `x`, which the derived
// contract's `x` shares the name of: the spec function's body is code, whose `x` the compiler
// resolves to the base's declaration (slot 0), and the invariant is written in `Base`, where only
// the base's `x` is visible. Both read slot 0 in `Derived` too; the derived contract's spec reads
// its own `x`, at slot 1.
/// @custom:invariant x <= 100
contract Base {
    uint256 private x;
    function current() internal view returns (uint256) { return x; }
    // name mode: `x` names more than one state variable in `Derived`'s hierarchy
    /// @custom:requires v <= 100
    /// @custom:ensures current() == v
    function setBase(uint256 v) external { x = v; }
}
contract Derived is Base {
    uint256 public x;
    /// @custom:ensures x == v + 1
    function set(uint256 v) external { x = v + 1; }
}
