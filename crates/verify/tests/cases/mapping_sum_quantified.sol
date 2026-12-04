// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A quantified assumption over a mapping that `sum` names keeps its strength: an entry's bound by
// the sum holds at every key, so it does not narrow a requires to keys already known bounded.
contract SumQuantified {
    mapping(address => uint256) internal m;
    mapping(address => uint256) internal n;

    /// @custom:requires forall address b :: n[b] == m[b]
    /// @custom:ensures forall address b :: b != a ==> n[b] == m[b]
    function ok_frame_others(address a, uint256 x) internal {
        m[a] = m[a] + x;
    }

    /// @custom:requires forall address b :: n[b] == m[b]
    /// @custom:ensures forall address b :: n[b] == m[b]
    function ok_frame_all(address a, uint256 x) internal {
        m[a] = m[a] + x;
        n[a] = n[a] + x;
    }

    /// @custom:ensures forall address b :: m[b] <= sum(m)
    function ok_every_entry_bounded() internal view {}

    /// @custom:requires forall address b :: n[b] == m[b]
    /// @custom:ensures forall address b :: n[b] == m[b]
    function bad_frame_lost(address a, uint256 x) internal {
        m[a] = m[a] + x;
    }
}
