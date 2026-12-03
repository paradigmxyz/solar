// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The import names a file that is not there: the run cannot start, which says nothing of whether
// the file verifies.
import {Gone} from "./auxiliary/gone.sol";

contract MissingImport {
    /// @custom:ensures result == x
    function id(uint256 x) external pure returns (uint256 result) {
        result = x;
    }
}
