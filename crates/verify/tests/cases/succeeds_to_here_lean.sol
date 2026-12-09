// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The succeeds-if of a function with a @custom:succeeds-to-here statement holds only up to it:
// the Lean export, whose succeedsIf says that the call returns, refuses it.
contract PartialLiveness {
    uint256 internal x;

    /// @custom:succeeds-if true
    function stop() external {
        /// @custom:succeeds-to-here
        x = 1;
        revert();
    }
}
