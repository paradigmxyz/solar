// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Refutation under quantified invariants: a grounded query's model is checked against the
// quantified facts (instantiated where it violates them, then asked again), so a wrong claim
// gets a counterexample rather than an unknown.
/// @custom:invariant forall address a :: bal[a] <= total
/// @custom:invariant forall address a, address b :: allow[a][b] <= bal[a]
/// @custom:invariant forall address a :: bal[a] * bal[a] <= total * total
contract Refute {
    mapping(address => uint256) bal;
    mapping(address => mapping(address => uint256)) allow;
    uint256 total;

    // expect: counterexample
    /// @custom:ensures result < total
    function bad_read(address a, address b) public view returns (uint256 result) {
        result = allow[a][b];
    }

    // expect: counterexample
    /// @custom:ensures result * result < total * total
    function bad_square(address a) public view returns (uint256 result) {
        result = bal[a];
    }

    // The model must satisfy the invariant at keys the claim does not name: here bal[c] for the
    // c the model picks is pinned by the invariant, so the counterexample respects it.
    // expect: counterexample
    /// @custom:ensures bal[a] + bal[b] <= total
    function bad_two(address a, address b) public view {}

    // Total is written, so no invariant fixes it at its constructor value.
    function ok_grow(uint256 x) public {
        total += x;
    }

    /// @custom:ensures result <= total
    function ok_read(address a, address b) public view returns (uint256 result) {
        result = allow[a][b];
    }
}
