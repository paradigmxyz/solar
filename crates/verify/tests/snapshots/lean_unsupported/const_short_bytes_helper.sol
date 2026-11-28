// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// Inside a spec function, `L` is a `bytes32` constant: solar-verify right-pads `x` to compare.
contract C {
    bytes32 constant L = 0x0100000000000000000000000000000000000000000000000000000000000000;

    // expect: comparison of `bytes1` with `bytes32`: solar-verify right-pads the narrower
    function eq(bytes1 x) public pure returns (bool) {
        return x == L;
    }

    /// @custom:requires a == 0x01
    /// @custom:ensures eq(a)
    function f(bytes1 a) external pure {}
}
