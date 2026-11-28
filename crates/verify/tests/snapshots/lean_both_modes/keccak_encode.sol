// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// keccak256(abi.encode(..)) of value-typed words exports as `.keccak [..]`: Keccak-256 of the
// arguments' 32-byte words, concatenated, which is their ABI encoding.
contract C {
    /// @custom:ensures r == keccak256(abi.encode(x, uint256(2)))
    function words(uint256 x) external pure returns (bytes32 r) {
        r = keccak256(abi.encode(x, uint256(2)));
    }

    /// @custom:ensures r == keccak256(abi.encode(a, s, b, h))
    function kinds(address a, int8 s, bool b, bytes32 h) external pure returns (bytes32 r) {
        r = keccak256(abi.encode(a, s, b, h));
    }
}
