// A goal with a universal statement in an implication's antecedent: its skolemized form is a
// stronger goal, so a model of that is no counterexample. The postcondition holds.
pragma solidity ^0.8.0;

/// @custom:invariant forall address a :: bal[a] <= total
contract C {
    mapping(address => uint256) bal;
    uint256 total;

    /// @custom:ensures (forall uint256 i :: i == 0) ==> false
    function ok_antecedent() external view {}

    function grow(uint256 n) external {
        total += n;
    }
}
