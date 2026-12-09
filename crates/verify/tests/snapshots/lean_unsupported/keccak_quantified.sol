// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// keccak256 under a quantifier claims something of keccak256 over every value of the binders the
// hashed bytes read; over two words of them its injectivity is false (collisions exist).
contract C {
    // expect: keccak256 under a quantifier states a property of keccak256 over every value of the binders (such as injectivity), which keccak256 cannot be shown to have. The hashed bytes range over 2^512 values of the binders, more than keccak256's 2^256 outputs: collisions exist, so injectivity over them is false. solar-verify holds it only under its trusted keccak model; not exported
    /// @custom:ensures forall uint256 a :: forall uint256 b :: forall uint256 c :: forall uint256 d :: keccak256(abi.encode(a, b)) == keccak256(abi.encode(c, d)) ==> a == c
    function f() external pure {}
}
