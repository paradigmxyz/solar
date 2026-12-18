// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

library Clamp {
    function clamp(uint256 x) internal pure returns (uint256) {
        return x > 1000 ? 1000 : x;
    }
}
