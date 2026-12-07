pragma solidity ^0.8.20;

/// Mutation testing over a baseline that verifies only in part: `mutate` runs the mutants of the
/// functions whose baseline verifies and reports the others as skipped, with the reason
/// (tests/snapshots/mutate_baseline.*). As a case file it pins that baseline.
contract MutateBaseline {
    /// The baseline verifies: its mutants are run.
    /// @custom:ensures result == a + 1
    function ok_verifies(uint256 a) public pure returns (uint256) {
        return a + 1;
    }

    /// The baseline has a counterexample: the spec does not hold of the code as written, so it
    /// would "kill" every mutant.
    // expect: postcondition not satisfied
    /// @custom:ensures result == a + 2
    function bad_counterexample(uint256 a) public pure returns (uint256) {
        return a + 1;
    }

    /// The baseline is not supported: the spec names a function this contract does not have,
    /// as a spec written for a derived contract does on its abstract base.
    // expect: unknown function `_derivedStorage`
    /// @custom:ensures result == _derivedStorage(a)
    function bad_unsupported(uint256 a) public pure returns (uint256) {
        return a + 1;
    }

    /// No spec of its own, and the one function that reaches it does not verify.
    function _scaled(uint256 a) internal pure returns (uint256) {
        return a * 2;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == a * 3
    function bad_scales(uint256 a) public pure returns (uint256) {
        return _scaled(a);
    }

    /// No spec of its own, and one of the two functions that reach it verifies: its mutants are
    /// run there, and a survivor says where it was not checked.
    function _shifted(uint256 a) internal pure returns (uint256) {
        return a + 3;
    }

    /// @custom:ensures result > a
    function ok_shifts(uint256 a) public pure returns (uint256) {
        return _shifted(a);
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == a + 4
    function bad_shifts(uint256 a) public pure returns (uint256) {
        return _shifted(a);
    }

    /// Verified only inlined into `ok_inlines`, which has no spec of its own: the assert is
    /// checked there, and so are its mutants.
    function _bounded(uint256 a) internal pure returns (uint256) {
        assert(a <= 100);
        return a;
    }

    function ok_inlines(uint256 a) public pure returns (uint256) {
        require(a <= 100);
        return _bounded(a);
    }

    /// Overloads are verified under one name: neither has a baseline when one does not verify.
    /// @custom:ensures result == a + 1
    function bad_overloaded(uint256 a) public pure returns (uint256) {
        return a + 1;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == a + b + 1
    function bad_overloaded(uint256 a, uint256 b) public pure returns (uint256) {
        return a + b;
    }
}
