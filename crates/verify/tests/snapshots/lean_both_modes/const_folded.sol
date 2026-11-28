// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// A constant whose initializer folds to a literal exports as that literal: keccak256 of bytes the
// source gives is the real hash, and arithmetic over number literals folds exactly, as solc does.
// keccak256 of such bytes in a spec is the same literal.
bytes32 constant FILE_TAG = keccak256("file.tag");

contract C {
    bytes32 constant TAG = keccak256("receipt.settle.fill.v1");
    bytes32 constant PACKED = keccak256(abi.encodePacked("receipt.", hex"0102"));
    uint256 constant BIG = 2 ** 200 + 1;
    uint256 constant EXACT = (7 / 2) * 2;
    int256 constant NEG = -3 * 5;

    /// @custom:ensures r == TAG
    function tag() external pure returns (bytes32 r) {
        r = TAG;
    }

    /// @custom:ensures r == keccak256(abi.encode(TAG, x))
    function tagEncode(uint256 x) external pure returns (bytes32 r) {
        r = keccak256(abi.encode(TAG, x));
    }

    /// @custom:ensures r == keccak256(bytes("receipt.settle.fill.v1"))
    function tagBytes() external pure returns (bytes32 r) {
        r = keccak256(abi.encodePacked("receipt.settle.", "fill.v1"));
    }

    /// @custom:ensures r == FILE_TAG && PACKED != FILE_TAG
    function fileTag() external pure returns (bytes32 r) {
        r = FILE_TAG;
    }

    /// @custom:ensures r == BIG + EXACT
    function sum() external pure returns (uint256 r) {
        r = BIG + EXACT;
    }

    /// @custom:ensures r == NEG
    function neg() external pure returns (int256 r) {
        r = NEG;
    }
}
