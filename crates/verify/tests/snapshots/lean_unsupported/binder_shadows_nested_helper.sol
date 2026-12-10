// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The same, through a spec function the one called calls.
contract C {
    uint256 x;

    function inner(uint256 a) public view returns (uint256) {
        return a + x;
    }

    function outer(uint256 a) public view returns (uint256) {
        return inner(a);
    }

    // expect: spec function `inner` reads `x`, which a quantifier binder in scope also names (solar-verify would read the binder there)
    /// @custom:ensures forall uint256 x :: outer(1) >= 1 || x == 0
    function f() external view {}
}
