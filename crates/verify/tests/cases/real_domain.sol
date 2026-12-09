// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `real` is the mathematical reals: a quantifier over it ranges over irrational numbers too, so
// a real square root of 2 exists (no rational one does), and a claim that every real misses it
// fails.
contract RealDomain {
    /// @custom:ensures exists real x :: x * x == 2
    function ok_irrational_root() public pure {}

    /// @custom:ensures exists real x :: x * x == 4
    function ok_rational_root() public pure {}

    // expect: postcondition
    /// @custom:ensures forall real x :: x * x != 2
    function bad_no_irrational_root() public pure {}
}
