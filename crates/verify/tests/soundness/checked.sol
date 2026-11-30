// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A @custom:check claim is assumed by the proof and enforced by the instrumented code, which the
// oracle runs: strong is proved and holds there; weak is refused, and a verifier that claimed it
// would be caught.
contract Checked {
    /// @custom:ensures result < 1000
    function strong(uint256 x) external pure returns (uint256) {
        /// @custom:check x < 1000
        uint256 y = x;
        return y;
    }

    /// @custom:ensures result < 10
    function weak(uint256 x) external pure returns (uint256) {
        /// @custom:check x < 1000
        uint256 y = x;
        return y;
    }
}
