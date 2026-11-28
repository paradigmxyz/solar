// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// The same `N` without another size: before, the spelling map took `Other.N` = 3 for it (it
// reads no expression initializer, so Target's `N` was no conflict) and proved `r == 3`; the
// compiled code returns 7. A constant the map cannot read now makes its spelling ambiguous.
contract Other { uint256 constant N = 3; }
contract Target {
    uint256 constant N = (7 / 2) * 2;
    /// @custom:ensures r == 3
    function wrong_length() external pure returns (uint256 r) {
        uint256[N] memory a;
        return a.length;
    }
}
