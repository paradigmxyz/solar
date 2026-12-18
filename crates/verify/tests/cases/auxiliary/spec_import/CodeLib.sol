// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A library spec_import_code.sol loads only by spec-import.
library CodeLib {
    function id(uint256 x) internal pure returns (uint256) {
        return x;
    }
}
