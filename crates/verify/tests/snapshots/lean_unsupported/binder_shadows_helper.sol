// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// solar-verify reads a name a quantifier binder in scope has as that binder, even inside a spec
// function it unfolds there; the export reads the function's own parameter. They disagree.
contract C {
    function low(int8 x) public pure returns (int8) {
        return x & -128;
    }

    // expect: spec function `low` reads `x`, which a quantifier binder in scope also names (solar-verify would read the binder there)
    /// @custom:ensures forall uint8 x :: low(y) < 0 || x >= 0
    function f(int8 y) external pure {}
}
