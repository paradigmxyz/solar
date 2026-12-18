// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The verifier proves len, but the oracle cannot pass a bytes argument: the run has no evidence
// about the proof, and must not pass.
contract Untestable {
    /// @custom:ensures result == b.length
    function len(bytes memory b) public pure returns (uint256 result) {
        result = b.length;
    }
}
