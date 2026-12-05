// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A call of a deterministic pure function is its spec-level application: a spec naming f(x)
// sees what the code's call returned.
library Px {
    function f(uint256 x) internal pure returns (uint256) {
        unchecked {
            uint256 y = x * 3;
            return y + 1;
        }
    }

    function twice(uint256 x) internal pure returns (uint256) {
        uint256 a = f(x);
        return a + a;
    }

    // reads memory: no function of its arguments
    function freePtr() internal pure returns (uint256 p) {
        assembly {
            p := mload(0x40)
        }
    }
}

contract PureLink {
    /// @custom:ensures result == Px.f(x)
    function ok_link(uint256 x) public pure returns (uint256 result) {
        return Px.f(x);
    }

    /// @custom:ensures result == 2 * Px.f(x)
    function ok_transitive(uint256 x) public pure returns (uint256 result) {
        require(x < 2 ** 200);
        return Px.twice(x);
    }

    /// @custom:ensures forall uint256 j :: j < n ==> out[j] == Px.f(j)
    function ok_loop(uint256 n) public pure returns (uint256[] memory out) {
        out = new uint256[](n);
        /// @custom:invariant i <= n && out.length == n
        /// @custom:invariant forall uint256 j :: j < i ==> out[j] == Px.f(j)
        for (uint256 i = 0; i < n; i++) {
            out[i] = Px.f(i);
        }
    }

    /// @custom:ensures result == Px.f(x) + 1
    function bad_link(uint256 x) public pure returns (uint256 result) {
        return Px.f(x);
    }

    // two calls of a pure function that reads memory differ once memory is allocated
    /// @custom:ensures result
    function bad_not_deterministic() public pure returns (bool result) {
        uint256 a = Px.freePtr();
        uint256[] memory xs = new uint256[](4);
        xs[0] = 1;
        return a == Px.freePtr();
    }
}
