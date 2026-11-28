pragma solidity ^0.8.20;
// `N` has two values by name, one per contract. With the compiler's names the local
// `uint256[N]` is Target's `N`, 2, and a size that is an expression of constants folds too; in
// name mode the file is refused rather than read as an empty dynamic array.
contract Other { uint256 constant N = 1; }
contract Target {
    uint256 constant N = 2;
    uint256 constant M = N * 3 + 1;
    /// @custom:ensures r == 0
    function bad_f() external pure returns (uint256 r) {
        uint256[N] memory a;
        return a.length;
    }
    /// @custom:ensures r == 2
    function ok_f() external pure returns (uint256 r) {
        uint256[N] memory a;
        return a.length;
    }
    /// @custom:ensures r == 6
    function ok_expr() external pure returns (uint256 r) {
        uint256[M - 1] memory b;
        return b.length;
    }
}
