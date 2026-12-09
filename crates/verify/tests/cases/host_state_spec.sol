// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A loop invariant of a library function inlined into a contract may name the contract's state.
library Walk {
    function count(mapping(uint256 => bool) storage m, uint256 n) internal view returns (uint256 c) {
        /// @custom:invariant c <= i
        /// @custom:invariant marked ==> c == 0
        for (uint256 i = 0; i < n; i++) {
            if (m[i]) c++;
        }
    }
}

contract Host {
    mapping(uint256 => bool) seen;
    bool marked;

    // writes the state, which otherwise stays at its constructor value
    function set(uint256 k, bool s, bool m) public {
        seen[k] = s;
        marked = m;
    }

    /// @custom:requires marked ==> (forall uint256 k :: !seen[k])
    /// @custom:ensures marked ==> result == 0
    function ok_host_state(uint256 n) public view returns (uint256 result) {
        return Walk.count(seen, n);
    }

    /// @custom:ensures result == 0
    function bad_unmarked(uint256 n) public view returns (uint256 result) {
        return Walk.count(seen, n);
    }
}
