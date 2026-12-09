// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A pure function's contract is assumed only in proofs its own proof cannot rest on: two
// contracts whose specs name each other, or whose calls and specs reach each other, prove
// nothing about each other. Nor is it assumed where its succeeds-if holds only up to a
// `@custom:succeeds-to-here` statement: such a function need not return.

library Circle {
    // expect: postcondition not satisfied
    /// @custom:succeeds-if true
    /// @custom:ensures bad_g(x) == bad_g(x)
    /// @custom:ensures result == 0
    /// @custom:ensures result == 1
    function bad_f(uint256 x) internal pure returns (uint256 result) {
        result = 0;
        return result;
    }

    // expect: postcondition not satisfied
    /// @custom:succeeds-if true
    /// @custom:ensures bad_f(x) == bad_f(x)
    /// @custom:ensures result == 0
    /// @custom:ensures result == 1
    function bad_g(uint256 x) internal pure returns (uint256 result) {
        result = 0;
        return result;
    }
}

// outer calls bad_inner through a using-for, and bad_inner's spec names outer. outer verifies
// only through bad_inner's contract, which fails.
library Chain {
    using Chain for uint256;

    /// @custom:succeeds-if true
    /// @custom:ensures result == 0
    /// @custom:ensures result == 1
    function outer(uint256 x) internal pure returns (uint256 result) {
        uint256 r = x.bad_inner();
        return r;
    }

    // expect: postcondition not satisfied
    /// @custom:succeeds-if true
    /// @custom:ensures outer(x) == outer(x)
    /// @custom:ensures result == 0
    /// @custom:ensures result == 1
    function bad_inner(uint256 x) internal pure returns (uint256 result) {
        result = x - x;
    }
}

library Partial {
    /// @custom:succeeds-if true
    /// @custom:ensures result == 0
    /// @custom:ensures result == 1
    function never(uint256 x) internal pure returns (uint256 result) {
        result = x;
        /// @custom:succeeds-to-here
        revert();
    }
}

contract PureContractCycle {
    function use(uint256 x) external pure returns (uint256) {
        return Circle.bad_f(x) + Chain.outer(x);
    }

    /// @custom:ensures Partial.never(x) == Partial.never(x) && x == x + 1
    function bad_partial(uint256 x) public pure {}
}
