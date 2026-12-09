// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// stop's succeeds-if promises only that the marked statement is reached, which no sample
// observes: its samples are no evidence about the proof, so the run must not pass. g is
// exercised.
contract PartialLive {
    uint256 internal x;

    /// @custom:succeeds-if true
    function stop() external {
        /// @custom:succeeds-to-here
        x = 1;
        revert();
    }

    /// @custom:ensures result == y + 1
    function g(uint8 y) external pure returns (uint256 result) {
        result = uint256(y) + 1;
    }
}
