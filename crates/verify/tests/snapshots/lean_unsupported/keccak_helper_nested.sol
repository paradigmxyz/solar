// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The hash is two spec functions down.
contract C {
    function inner(uint256 x, uint256 y) public pure returns (bytes32) {
        return keccak256(abi.encode(x, y));
    }
    function outer(uint256 x, uint256 y) public pure returns (bytes32) {
        return inner(x, y);
    }
    /// @custom:ensures outer(1, 2) == inner(1, 2)
    function g() external pure {}
    // expect: spec function `outer` is a keccak256 term: keccak256 under a quantifier
    /// @custom:ensures forall uint256 a :: forall uint256 b :: outer(a, b) == outer(b, a) ==> a == b
    function f() external pure {}
}
