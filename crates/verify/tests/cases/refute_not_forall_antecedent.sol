// A negated universal statement in an antecedent: skolemizing the goal weakens it, so a model of
// that is no counterexample. The postcondition holds.
pragma solidity ^0.8.0;

/// @custom:invariant forall address a :: bal[a] <= total
contract C {
    mapping(address => uint256) bal;
    uint256 total;

    /// @custom:ensures (!(forall uint256 i :: i == i)) ==> false
    function ok_not_forall_antecedent() external view {}

    function grow(uint256 n) external {
        total += n;
    }
}
