// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A trusted function whose only spec is a succeeds-if no sample satisfies: returns don't test it,
// so the check must not pass.
contract SucceedsOnly {
    /// @custom:trusted
    /// @custom:succeeds-if x == 123456789123456789123456789
    function pick(uint256 x) public pure returns (uint256 result) {
        result = x;
    }
}
