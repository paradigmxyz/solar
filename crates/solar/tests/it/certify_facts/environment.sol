// SPDX-License-Identifier: MIT
// Reads of the block and the transaction in code: each is outside the certified subset
// (environment), and a variable named `block` is not the global.
pragma solidity ^0.8.20;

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

    function shadow(uint256 block) external pure returns (uint256) {
        return block + 1;
    }
}
