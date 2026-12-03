// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The import namespaces its names, which verification refuses; the file it names reads and
// parses: the loader refuses the file, and nothing else is wrong with it.
import "./checked.sol" as Checked;

contract NamespacedImport {
    /// @custom:ensures result == x
    function id(uint256 x) external pure returns (uint256 result) {
        result = x;
    }
}
