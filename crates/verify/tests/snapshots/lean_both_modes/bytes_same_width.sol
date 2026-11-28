// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// Comparisons of `bytesN` values of one width export, also through a ternary, a spec
// function's body reading a `bytes32` constant, and a hash (a `uint256` to solar-verify).
contract C {
    bytes32 constant L = 0x0100000000000000000000000000000000000000000000000000000000000000;

    function isL(bytes32 x) public pure returns (bool) {
        return x == L;
    }

    /// @custom:ensures r == (flag ? a : b)
    /// @custom:ensures isL(L)
    function f(bytes32 a, bytes32 b, bool flag) external pure returns (bytes32 r) {
        r = flag ? a : b;
    }

    /// @custom:ensures h == keccak256(abi.encode(a))
    function g(bytes32 a) external pure returns (bytes32 h) {
        h = keccak256(abi.encode(a));
    }
}
