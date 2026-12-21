// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The import namespaces its names, which verification refuses, and names a file that is not
// there: the run cannot start, which says nothing of whether the file verifies.
import "./auxiliary/gone.sol" as Gone;

contract NamespacedMissingImport {
    /// @custom:ensures result == x
    function id(uint256 x) external pure returns (uint256 result) {
        result = x;
    }
}
