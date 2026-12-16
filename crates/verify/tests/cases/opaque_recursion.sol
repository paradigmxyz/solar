// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A recursive opaque spec function may be revealed only with a decreases measure, proved to
// stay >= 0 and decrease at each recursive application: otherwise sum(n) = sum(n) + 1 proves
// anything.
library Rec {
    /// @custom:opaque
    /// @custom:decreases n
    function sum(uint256[8] memory c, uint256 n) internal pure returns (uint256) {
        return n == 0 || n > 8 ? 0 : c[n - 1] + sum(c, n - 1);
    }

    /// @custom:opaque
    function bad(uint256 n) internal pure returns (uint256) {
        return bad(n) + 1;
    }

    /// @custom:opaque
    /// @custom:decreases n
    function loops(uint256 n) internal pure returns (uint256) {
        return loops(n + 1);
    }
}

contract RecUse {
    /// @custom:ensures result == Rec.sum(c, 1)
    function ok_sum(uint256[8] memory c) public pure returns (uint256 result) {
        require(c[0] < 2 ** 128);
        /// @custom:reveal Rec.sum(c, 1)
        /// @custom:reveal Rec.sum(c, 0)
        result = c[0];
    }

    // expect: needs a `@custom:decreases` measure
    function bad_reveal(uint256 n) public pure {
        /// @custom:reveal Rec.bad(n)
        /// @custom:assert 1 == 2
        n;
    }
}

contract RecLoops {
    // expect: the decreases measure of recursive `loops` must stay >= 0 and decrease
    function bad_measure(uint256 n) public pure {
        /// @custom:reveal Rec.loops(n)
        n;
    }
}
