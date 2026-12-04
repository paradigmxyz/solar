// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

library Clock {
    function after_(uint256 t) internal view returns (bool) {
        return block.timestamp > t;
    }
}
