// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// stop's succeeds-if promises only that the marked statement is reached, which no sample
// observes: its revert is no violation, and its samples are no evidence. The check must not pass.
contract PartialTrusted {
    uint256 internal x;

    /// @custom:trusted
    /// @custom:succeeds-if true
    function stop() public {
        /// @custom:succeeds-to-here
        x = 1;
        revert();
    }
}
