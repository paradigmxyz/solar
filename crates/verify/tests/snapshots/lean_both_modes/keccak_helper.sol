// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// A spec function whose value is keccak256(abi.encode(..)) of words exports as one, called as a
// whole side of an equation an ensures states: the ensures, an operand of its `&&` or the
// consequent of its `==>`.
contract C {
    function pairHash(uint256 x, uint256 y) public pure returns (bytes32) {
        return keccak256(abi.encode(x, y));
    }

    function viaPair(uint256 x) public pure returns (bytes32) {
        return pairHash(x, 2);
    }

    /// @custom:ensures r == pairHash(x, 2)
    /// @custom:ensures x > 0 ==> r == viaPair(x)
    /// @custom:ensures r == keccak256(abi.encode(x, uint256(2))) && viaPair(x) == r
    function words(uint256 x) external pure returns (bytes32 r) {
        r = keccak256(abi.encode(x, uint256(2)));
    }
}
