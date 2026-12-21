// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

contract Base {
    function inc(uint256 x) internal pure returns (uint256) {
        return x + 1;
    }
}
