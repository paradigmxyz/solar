// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// `Target.N` is (7 / 2) * 2 = 7 in Solidity's exact arithmetic, which the size fold does not take
// (7 / 2 is no integer), and `Other.N` is 3: the size of `a` is unknown, in both modes, and is
// never `Other.N`'s by its spelling; the file is refused.
contract Other { uint256 constant N = 3; }
contract Target {
    uint256 constant N = (7 / 2) * 2;
    /// @custom:ensures r == 3
    function wrong_length() external pure returns (uint256 r) {
        uint256[N] memory a;
        uint256[1 + 1] memory b;
        return a.length + b.length - 2;
    }

    /// @custom:ensures r == 3
    function wrong_length_alone() external pure returns (uint256 r) {
        uint256[N] memory a;
        return a.length;
    }
}
