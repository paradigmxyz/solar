// SPDX-License-Identifier: MIT
// Reads of the block and the transaction in code: each is outside the certified subset
// (environment), whatever the base's spelling and in imported library code too, and a
// variable named `block` is not the global.
pragma solidity ^0.8.20;

import {Clock} from "./auxiliary/clock.sol";

contract Environment {
    uint256 public deadline;

    function open() external view returns (bool) {
        return block.timestamp < deadline;
    }

    function chain() external view returns (uint256) {
        return block.chainid;
    }

    function sender() external view returns (bool) {
        return tx.origin == msg.sender;
    }

    function parenthesized() external view returns (uint256, address) {
        return ((block).number, (tx).origin);
    }

    function later() external view returns (bool) {
        return Clock.after_(deadline);
    }

    function shadow(uint256 block) external pure returns (uint256) {
        return block + 1;
    }
}
