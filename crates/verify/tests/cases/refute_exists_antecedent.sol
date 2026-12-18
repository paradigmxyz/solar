// An implication whose antecedent has a quantifier is weakened when its goal is skolemized, so a
// model of that is no counterexample: the tautology verifies.
pragma solidity ^0.8.0;

/// @custom:invariant forall uint256 j :: j == j
contract C {
    /// @custom:ensures (exists uint256 i :: false) ==> false
    function ok_exists_antecedent() external pure {}
}
