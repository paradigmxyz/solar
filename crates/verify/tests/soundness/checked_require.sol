// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A @custom:check is assumed as the builtin `require` enforces it, and `--instrument` writes it
// as one. A mutant that declares `require` (SHB) would capture the instrumented check: the
// verifier refuses the file, so the mutant proves nothing.
contract CheckedRequire {
    uint256 total;

    /// @custom:ensures result < 1000
    function strong(uint256 x) external pure returns (uint256) {
        /// @custom:check x < 1000
        uint256 y = x;
        return y;
    }

    function add(uint256 a) external {
        require(a < 10);
        total += a;
    }
}
