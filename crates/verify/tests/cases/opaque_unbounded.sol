// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `@custom:unbounded` on an opaque spec function: its applications are mathematical integers, so
// a reveal equates the body with the application even past the return type's range (a sum of
// unconstrained terms), and code may not call it.
library S {
    /// @custom:opaque
    /// @custom:unbounded
    /// @custom:decreases n
    function sum(uint256 n) internal pure returns (uint256) {
        return n == 0 ? 0 : 2 ** 255 + sum(n - 1);
    }

    /// @custom:opaque
    /// @custom:decreases n
    function boundedSum(uint256 n) internal pure returns (uint256) {
        return n == 0 ? 0 : 2 ** 255 + boundedSum(n - 1);
    }
}

contract Unbounded {
    function ok_unfold(uint256 n) public pure returns (uint256 m) {
        require(n > 0);
        m = n;
        /// @custom:reveal S.sum(m)
        /// @custom:assert S.sum(m) == 2 ** 255 + S.sum(m - 1)
        m = m - 1;
    }

    /// A bounded application lies in uint256: past it the reveal says nothing.
    function bad_bounded(uint256 n) public pure returns (uint256 m) {
        require(n > 0);
        m = n;
        /// @custom:reveal S.boundedSum(m)
        /// @custom:assert S.boundedSum(m) == 2 ** 255 + S.boundedSum(m - 1)
        m = m - 1;
    }
}
