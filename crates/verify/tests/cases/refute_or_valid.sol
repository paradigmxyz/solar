// A fact that is a disjunction of universal statements: checking each statement with the others
// taken as true says nothing of the disjunction, so such a model is no counterexample.
pragma solidity ^0.8.0;

/// @custom:invariant (forall uint256 i :: i == 0) || (forall uint256 j :: flag)
contract C {
    bool flag = true;

    /// @custom:ensures flag
    function ok_or_invariant() external view {}

    function set() external {
        flag = true;
    }
}
