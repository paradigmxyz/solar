// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// Automatic field-level havoc for structs and ERC-7201 roots, plus `@custom:modifies` for
// quantifier-free sub-mapping and nested-struct framing.

contract FieldLevelHavoc {
    struct Store {
        mapping(uint256 => uint256) counts;
        mapping(address => uint256) fees;
        uint256 version;
    }

    // keccak256("solar.verify.test.FieldLevelHavoc")
    bytes32 private constant SLOT =
        0x1111111111111111111111111111111111111111111111111111111111111111;

    function _store() private pure returns (Store storage $) {
        assembly {
            $.slot := SLOT
        }
    }

    /// @custom:ensures _store().counts[id] == old(_store().counts[id]) + delta
    function _bumpCount(uint256 id, uint256 delta) internal {
        _store().counts[id] += delta;
    }

    // Without any frame spec on `_bumpCount`, sibling fields (`fees`, `version`) are preserved
    // automatically by field-level havoc.
    /// @custom:ensures _store().counts[id] == old(_store().counts[id]) + delta
    /// @custom:ensures _store().fees[who] == old(_store().fees[who])
    /// @custom:ensures _store().version == old(_store().version)
    function ok_erc7201_sibling_preserved(uint256 id, address who, uint256 delta) external {
        _bumpCount(id, delta);
    }

    // Untouched field `counts` is NOT preserved at other keys without `@custom:modifies` or a frame.
    // expect: counterexample
    /// @custom:ensures id != other ==> _store().counts[other] == old(_store().counts[other])
    function bad_erc7201_same_field_havocked(uint256 id, uint256 other, uint256 delta) external {
        _bumpCount(id, delta);
    }

    // Loops writing only `counts` automatically preserve `version` and `fees` without loop invariants.
    /// @custom:ensures _store().version == old(_store().version)
    /// @custom:ensures _store().fees[who] == old(_store().fees[who])
    function ok_loop_erc7201_sibling_preserved(uint256 n, address who) external {
        uint256 i = 0;
        while (i < n) {
            _store().counts[i] += 1;
            i++;
        }
    }
}

library BucketOps {
    struct Bucket {
        mapping(address => uint256) bal;
        uint256 tot;
    }

    /// @custom:modifies b.bal[o], b.tot
    /// @custom:ensures b.bal[o] == old(b.bal[o]) + a
    /// @custom:ensures b.tot == old(b.tot) + a
    function credit(Bucket storage b, address o, uint256 a) internal {
        b.bal[o] += a;
        b.tot += a;
    }
}

/// @custom:ghost uint256 gOps
contract ModifiesClauses {
    struct Root {
        mapping(uint256 => mapping(uint256 => BucketOps.Bucket)) buckets;
        mapping(uint256 => address) tokens;
        uint256 tag;
    }

    // keccak256("solar.verify.test.ModifiesClauses")
    bytes32 private constant ROOT_SLOT =
        0x2222222222222222222222222222222222222222222222222222222222222222;

    mapping(address => uint256) public balances;
    uint256 public total;

    function _root() private pure returns (Root storage $) {
        assembly {
            $.slot := ROOT_SLOT
        }
    }

    /// @custom:modifies _root().buckets[s][c].bal[o], _root().buckets[s][c].tot, gOps
    /// @custom:ensures _root().buckets[s][c].bal[o] == old(_root().buckets[s][c].bal[o]) + a
    /// @custom:ensures _root().buckets[s][c].tot == old(_root().buckets[s][c].tot) + a
    /// @custom:ensures gOps == old(gOps) + 1
    function _addBucket(uint256 s, uint256 c, address o, uint256 a) internal {
        _root().buckets[s][c].bal[o] += a;
        _root().buckets[s][c].tot += a;
        /// @custom:ghost gOps = gOps + 1
        return;
    }

    // Caller proves full quantified frame and sibling preservation quantifier-free via modifies.
    /// @custom:ensures _root().buckets[s][c].bal[o] == old(_root().buckets[s][c].bal[o]) + a
    /// @custom:ensures _root().buckets[s][c].tot == old(_root().buckets[s][c].tot) + a
    /// @custom:ensures forall uint256 _s, uint256 _c, address _o :: (_s != s || _c != c || _o != o) ==> _root().buckets[_s][_c].bal[_o] == old(_root().buckets[_s][_c].bal[_o])
    /// @custom:ensures forall uint256 _s, uint256 _c :: (_s != s || _c != c) ==> _root().buckets[_s][_c].tot == old(_root().buckets[_s][_c].tot)
    /// @custom:ensures _root().tokens[c2] == old(_root().tokens[c2])
    /// @custom:ensures _root().tag == old(_root().tag)
    /// @custom:ensures total == old(total)
    /// @custom:ensures gOps == old(gOps) + 1
    function ok_caller_nested_modifies(
        uint256 s,
        uint256 c,
        uint256 c2,
        address o,
        uint256 a
    ) external {
        _addBucket(s, c, o, a);
    }

    // Wrong claim on caller refutes cleanly with a counterexample (no quantifiers!).
    // expect: counterexample
    /// @custom:ensures false
    function bad_caller_probe(uint256 s, uint256 c, address o, uint256 a) external {
        _addBucket(s, c, o, a);
    }

    // Multiple potentially aliasing modifies paths (from == to or from != to).
    /// @custom:requires balances[from] >= amt
    /// @custom:modifies balances[from], balances[to]
    /// @custom:ensures from == to ==> balances[from] == old(balances[from])
    /// @custom:ensures from != to ==> balances[from] == old(balances[from]) - amt
    /// @custom:ensures from != to ==> balances[to] == old(balances[to]) + amt
    function ok_transfer_modifies(address from, address to, uint256 amt) public {
        require(balances[from] >= amt);
        balances[from] -= amt;
        balances[to] += amt;
    }

    /// @custom:requires balances[from] >= amt
    /// @custom:ensures other != from && other != to ==> balances[other] == old(balances[other])
    /// @custom:ensures total == old(total)
    function ok_caller_transfer_frame(address from, address to, address other, uint256 amt) external {
        ok_transfer_modifies(from, to, amt);
    }

    // Library function with `@custom:modifies` on its storage parameter.
    /// @custom:ensures _root().buckets[s][c].bal[o] == old(_root().buckets[s][c].bal[o]) + a
    /// @custom:ensures other != o ==> _root().buckets[s][c].bal[other] == old(_root().buckets[s][c].bal[other])
    /// @custom:ensures _root().tag == old(_root().tag)
    function ok_lib_storage_param_modifies(
        uint256 s,
        uint256 c,
        address o,
        address other,
        uint256 a
    ) external {
        BucketOps.credit(_root().buckets[s][c], o, a);
    }

    // Negative: writing an unlisted key fails modifies check.
    // expect: function modifies storage outside its @custom:modifies clause
    /// @custom:modifies balances[a]
    function bad_modifies_wrong_key(address a, address b) external {
        balances[b] += 1;
    }

    // Negative: writing an unlisted state variable fails modifies check.
    // expect: function modifies storage outside its @custom:modifies clause
    /// @custom:modifies balances[a]
    function bad_modifies_other_var(address a) external {
        balances[a] += 1;
        total += 1;
    }

    // Negative: writing an unlisted sibling struct field fails modifies check.
    // expect: function modifies storage outside its @custom:modifies clause
    /// @custom:modifies _root().buckets[s][c].bal[o]
    function bad_modifies_sibling_field(uint256 s, uint256 c, address o, uint256 a) external {
        _root().buckets[s][c].bal[o] += a;
        _root().buckets[s][c].tot += a;
    }

    // Negative: writing an unlisted user ghost fails modifies check.
    // expect: function modifies storage outside its @custom:modifies clause
    /// @custom:modifies total
    function bad_modifies_unlisted_ghost() external {
        total += 1;
        /// @custom:ghost gOps = gOps + 1
        return;
    }
}
