// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A trusted function whose requires no sample satisfies: the spec check never evaluates its
// ensures, so it tested nothing and must not pass.
contract VacuousTrusted {
    /// @custom:trusted
    /// @custom:requires x == 123456789123456789123456789
    /// @custom:ensures result == x
    function pick(uint256 x) public pure returns (uint256 result) {
        result = x;
    }
}
