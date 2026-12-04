// SPDX-License-Identifier: MIT
// A source written for 0.6.12, where `total + x` wraps: the compiler gives it 0.8's checked
// arithmetic, so the facts refuse it (language version).
pragma solidity 0.6.12;

contract LegacyPragma {
    uint256 public total;

    function add(uint256 x) external returns (uint256) {
        total = total + x;
        return total;
    }
}
