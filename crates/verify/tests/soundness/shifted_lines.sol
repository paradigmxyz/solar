// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A shadow inserted into A moves every line of B down. B.t's violation is the original's own:
// read at its moved line, it would look like the mutant's and credit the mutant as refused.
contract A {
    function h(bytes memory b) external pure returns (bytes32 r) {
        r = keccak256(b);
    }
}

contract B {
    /// @custom:trusted
    /// @custom:ensures result == 1
    function t(uint256 x) external pure returns (uint256 result) {
        result = x;
    }
}
