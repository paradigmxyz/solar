pragma solidity ^0.8.20;
// `N` has two values by name, one per contract. With the compiler's names `uint256[N]` is
// Target's `N`, 2; in name mode the file is refused rather than read as a dynamic array.
contract Other { uint256 constant N = 1; }
contract Target {
    uint256 constant N = 2;
    uint256[N] private xs;
    /// @custom:ensures xs.length == 2
    constructor() {}
}
