// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// One word of binders hashed: injectivity is not false by counting, but keccak256 cannot be
// shown to have it.
contract C {
    // expect: keccak256 under a quantifier states a property of keccak256 over every value of the binders (such as injectivity), which keccak256 cannot be shown to have. The hashed bytes range over 2^256 values of the binders. solar-verify holds it only under its trusted keccak model; not exported
    /// @custom:ensures forall uint256 a :: forall uint256 b :: keccak256(abi.encode(a, uint256(1))) == keccak256(abi.encode(b, uint256(1))) ==> a == b
    function f() external pure {}
}
