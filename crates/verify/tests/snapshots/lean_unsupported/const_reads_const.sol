// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// An initializer that reads another constant is evaluated with its types at each use, not folded.
contract C {
    uint256 constant A = 2;
    uint256 constant B = A + 1;
    // expect: constant `B` without a literal value
    /// @custom:ensures r == B
    function f() external pure returns (uint256 r) {
        r = B;
    }
}
