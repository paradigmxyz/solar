// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    function hashPair(uint256 x, uint256 y) public pure returns (bytes32) {
        return keccak256(abi.encode(x, y));
    }
    // expect: spec function `hashPair` is a keccak256 term: keccak256 under a quantifier
    /// @custom:ensures forall uint256 a :: forall uint256 b :: forall uint256 c :: forall uint256 d :: hashPair(a, b) == hashPair(c, d) ==> (a == c && b == d)
    function f() external pure {}
}
