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

// Refutation under quantified frames over nested mappings of structs and unchanged sibling fields.
contract RefuteNestedStructFrame {
    struct Bucket {
        mapping(address => uint256) bal;
        uint256 tot;
    }

    struct Entry {
        uint256 count;
        address tag;
    }

    mapping(uint256 => mapping(uint256 => Bucket)) buckets;
    mapping(uint256 => Entry) entries;

    /// @custom:ensures buckets[s][c].bal[o] == old(buckets[s][c].bal[o]) + a
    /// @custom:ensures buckets[s][c].tot == old(buckets[s][c].tot) + a
    /// @custom:ensures forall uint256 _s, uint256 _c, address _o :: (_s != s || _c != c || _o != o) ==> buckets[_s][_c].bal[_o] == old(buckets[_s][_c].bal[_o])
    /// @custom:ensures forall uint256 _s, uint256 _c :: (_s != s || _c != c) ==> buckets[_s][_c].tot == old(buckets[_s][_c].tot)
    function _add(uint256 s, uint256 c, address o, uint256 a) internal {
        buckets[s][c].bal[o] += a;
        buckets[s][c].tot += a;
    }

    // expect: counterexample
    /// @custom:ensures false
    function probe_nested(uint256 s, uint256 c, address o, uint256 a) public {
        _add(s, c, o, a);
    }

    // expect: counterexample
    /// @custom:ensures buckets[s][c].bal[o2] == old(buckets[s][c].bal[o2]) + 1
    function wrong_nested(uint256 s, uint256 c, address o, address o2, uint256 a) public {
        _add(s, c, o, a);
    }

    /// @custom:ensures buckets[s][c].bal[o] == old(buckets[s][c].bal[o]) + a
    /// @custom:ensures buckets[s][c].tot == old(buckets[s][c].tot) + a
    function ok_nested(uint256 s, uint256 c, address o, uint256 a) public {
        _add(s, c, o, a);
    }

    /// @custom:ensures entries[id].count == old(entries[id].count) + 1
    /// @custom:ensures forall uint256 _i :: _i != id ==> entries[_i].count == old(entries[_i].count)
    /// @custom:ensures forall uint256 _i :: entries[_i].tag == old(entries[_i].tag)
    function _bump(uint256 id) internal {
        entries[id].count += 1;
    }

    // expect: counterexample
    /// @custom:ensures false
    function probe_sibling(uint256 id) public {
        _bump(id);
    }

    // expect: counterexample
    /// @custom:ensures entries[id].tag == msg.sender
    function wrong_sibling(uint256 id) public {
        _bump(id);
    }

    /// @custom:ensures entries[id].count == old(entries[id].count) + 1
    /// @custom:ensures entries[id].tag == old(entries[id].tag)
    function ok_sibling(uint256 id) public {
        _bump(id);
    }
}
