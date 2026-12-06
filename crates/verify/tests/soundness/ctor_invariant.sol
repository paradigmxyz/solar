// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The constructor leaves `a > b` for every nonzero argument: the oracle deploys the contract with
// sampled arguments and reports the broken invariant.
/// @custom:invariant a <= b
contract CtorInvariant {
    uint256 a;
    uint256 b;

    constructor(uint256 x) {
        a = x;
    }

    function get() external view returns (uint256) {
        return a;
    }
}
