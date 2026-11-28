// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The hashed bytes mask the binders: every value of them is one input, so their domain says
// nothing about collisions, and the message does not count it.
contract C {
    // expect: keccak256 under a quantifier states a property of keccak256 over every value of the binders (such as injectivity), which keccak256 cannot be shown to have. solar-verify holds it only under its trusted keccak model; not exported
    /// @custom:ensures forall uint256 a :: forall uint256 b :: keccak256(abi.encode(a & 0, b & 0)) == keccak256(abi.encode(b & 0, a & 0))
    function f() external pure {}
}
