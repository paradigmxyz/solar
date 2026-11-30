// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Refutation where a loop havocs a mapping and its invariant frames every key but one: the
// model keeps moving a violation of the frame condition to fresh keys, so instances never settle
// it; its strengthening (the mapping equals the old one updated at that key) gives a model that
// satisfies it everywhere.
contract RefuteFrame {
    mapping(address => uint256) hits;

    // expect: counterexample
    /// @custom:ensures hits[who] == old(hits[who]) + n + 1
    function bad_count(address who, uint256 n) public {
        uint256 i = 0;
        /// @custom:invariant i <= n
        /// @custom:invariant hits[who] == old(hits[who]) + i
        /// @custom:invariant forall address a :: a != who ==> hits[a] == old(hits[a])
        while (i < n) {
            hits[who] += 1;
            i++;
        }
    }

    // expect: counterexample
    /// @custom:ensures n > 0 ==> (forall address a :: hits[a] == old(hits[a]))
    function bad_frame(address who, uint256 n) public {
        uint256 i = 0;
        /// @custom:invariant i <= n
        /// @custom:invariant hits[who] == old(hits[who]) + i
        /// @custom:invariant forall address a :: a != who ==> hits[a] == old(hits[a])
        while (i < n) {
            hits[who] += 1;
            i++;
        }
    }

    /// @custom:ensures hits[who] == old(hits[who]) + n
    /// @custom:ensures forall address a :: a != who ==> hits[a] == old(hits[a])
    function ok_count(address who, uint256 n) public {
        uint256 i = 0;
        /// @custom:invariant i <= n
        /// @custom:invariant hits[who] == old(hits[who]) + i
        /// @custom:invariant forall address a :: a != who ==> hits[a] == old(hits[a])
        while (i < n) {
            hits[who] += 1;
            i++;
        }
    }
}
