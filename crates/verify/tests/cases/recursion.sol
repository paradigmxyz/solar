// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Recursion without a contract is unfolded twice; a third nested call must be proved
// unreachable on the path, else the function fails.
library Rec {
    function wExp(int256 x) internal pure returns (uint256) {
        unchecked {
            if (x < 0) {
                return 1e36 / wExp(-x);
            }
            return uint256(x) + 1;
        }
    }

    function fact(uint256 n) internal pure returns (uint256) {
        if (n == 0) return 1;
        return n * fact(n - 1);
    }

    /// @custom:ensures result >= 1
    function ok_bounded(int256 x) internal pure returns (uint256 result) {
        require(x > -1000 && x < 1000);
        return wExp(x);
    }

    /// @custom:ensures x == -1 ==> result == 1e36 / 2
    function ok_negative(int256 x) internal pure returns (uint256 result) {
        require(x > -1000 && x < 1000);
        return wExp(x);
    }

    // wExp(type(int256).min) recurses on -x == x
    // expect: a third nested call of recursive `wExp` may be reached
    function bad_unbounded(int256 x) internal pure returns (uint256) {
        return wExp(x);
    }

    /// @custom:ensures result == 1
    function ok_shallow(uint256 n) internal pure returns (uint256 result) {
        require(n < 2);
        return fact(n);
    }

    // expect: a third nested call of recursive `fact` may be reached
    function bad_deep(uint256 n) internal pure returns (uint256) {
        require(n < 5);
        return fact(n);
    }
}

// A public function is verified on its own: it is the first unfolding of its recursive calls.
contract RecSelf {
    // the function being proved is the first unfolding: n < 2 leaves no third
    function ok_self(uint256 n) public pure returns (uint256) {
        require(n < 2);
        if (n == 0) return 1;
        return n * ok_self(n - 1);
    }

    // expect: a third nested call of recursive `bad_self` may be reached
    function bad_self(uint256 n) public pure returns (uint256) {
        require(n < 3);
        if (n == 0) return 1;
        return n * bad_self(n - 1);
    }
}
