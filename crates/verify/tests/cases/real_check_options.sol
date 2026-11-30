// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Call options on the callee hide no call of `real` in a @custom:check, so `--instrument` writes
// no `require` of it.
contract RealCheckOptions {
    // expect: `real` is proof-only, and a @custom:check runs as a `require` of code
    /// @custom:check real{gas: 1}(x) == x
    /// @custom:ensures result == x
    function bad_check_options(uint256 x) public pure returns (uint256) {
        return x;
    }
}
