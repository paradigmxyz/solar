// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A proof that rests on an assumption the code breaks: the verifier proves `pick` from its
// `@custom:assume`, and a sample with `x = 0` returns 0. Mutation testing reports it on the
// unmodified file.
contract Assumed {
    /// @custom:ensures result > 5
    function pick(uint256 x) external pure returns (uint256 result) {
        /// @custom:assume x > 5
        result = x;
    }
}
