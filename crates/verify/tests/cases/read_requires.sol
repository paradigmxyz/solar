// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// @custom:read-requires on a state variable: every read of it by code (an element, a field of an
// element, the whole variable, through a storage pointer, in an inlined call or a loop) owes the
// condition there, with the binders bound to the read's index values. Writes, specs and ghost
// code are no reads.
/// @custom:ghost uint256 seen
contract ReadHooks {
    struct Market {
        uint128 tickSpacing;
        uint128 total;
    }

    /// @custom:read-requires bytes32 id :: created[id]
    mapping(bytes32 => Market) internal markets;
    mapping(bytes32 => bool) internal created;

    modifier onlyCreated(bytes32 id) {
        require(created[id]);
        _;
    }

    // Writes are no reads, created or not.
    function ok_create(bytes32 id) public {
        markets[id] = Market(1, 0);
        markets[id].total = 5;
        created[id] = true;
    }

    function ok_delete(bytes32 id) public {
        delete markets[id];
        created[id] = false;
    }

    function ok_read_after_check(bytes32 id) public view returns (uint128) {
        require(created[id]);
        return markets[id].total;
    }

    // expect: read-requires does not hold at this read
    function bad_read_before_check(bytes32 id) public view returns (uint128 t) {
        t = markets[id].total;
        require(created[id]);
    }

    // expect: read-requires does not hold at this read
    function bad_other_key(bytes32 id, bytes32 other) public view returns (uint128) {
        require(created[id]);
        return markets[other].total;
    }

    // expect: read-requires does not hold at this read
    function bad_compound(bytes32 id) public {
        markets[id].total += 1;
    }

    // A pointer bound before the check reads its location where it is used.
    function ok_pointer(bytes32 id) public view returns (uint128) {
        Market storage m = markets[id];
        require(created[id]);
        return m.total;
    }

    // expect: read-requires does not hold at this read
    function bad_pointer(bytes32 id) public view returns (uint128 t) {
        Market storage m = markets[id];
        t = m.total;
        require(created[id]);
    }

    function ok_pointer_write(bytes32 id) public {
        Market storage m = markets[id];
        m.total = 3;
    }

    // Copying the element to memory reads it.
    // expect: read-requires does not hold at this read
    function bad_copy(bytes32 id) public view returns (uint128) {
        Market memory m = markets[id];
        return m.total;
    }

    function _total(bytes32 id) internal view returns (uint128) {
        return markets[id].total;
    }

    function ok_internal(bytes32 id) public view returns (uint128) {
        require(created[id]);
        return _total(id);
    }

    // expect: read-requires does not hold at this read
    function bad_internal(bytes32 id) public view returns (uint128) {
        return _total(id);
    }

    // Passing an element to a storage parameter reads it at the call.
    function _totalOf(Market storage m) internal view returns (uint128) {
        return m.total;
    }

    function ok_storage_arg(bytes32 id) public view returns (uint128) {
        require(created[id]);
        return _totalOf(markets[id]);
    }

    // expect: read-requires does not hold at this read
    function bad_storage_arg(bytes32 id) public view returns (uint128) {
        return _totalOf(markets[id]);
    }

    // A function with a contract owes the hook in its own proof, under its requires.
    /// @custom:requires created[id]
    function ok_contract(bytes32 id) public view returns (uint128) {
        return markets[id].total;
    }

    function ok_modifier(bytes32 id) public view onlyCreated(id) returns (uint128) {
        return markets[id].total;
    }

    function ok_loop(bytes32[] memory ids) public view returns (uint256 s) {
        for (uint256 i = 0; i < ids.length; i++) {
            if (created[ids[i]]) {
                s += markets[ids[i]].total;
            }
        }
    }

    // expect: read-requires does not hold at this read
    function bad_loop(bytes32[] memory ids) public view returns (uint256 s) {
        for (uint256 i = 0; i < ids.length; i++) {
            s += markets[ids[i]].total;
        }
    }

    // Specs and ghost code read freely.
    /// @custom:ensures old(markets[id].total) == markets[id].total
    function ok_spec_reads(bytes32 id) public {
        /// @custom:ghost seen = markets[id].total
        created[id] = created[id];
    }

    // expect: assembly
    function bad_asm(bytes32 id) public view returns (uint256 v) {
        require(created[id]);
        assembly {
            mstore(0, id)
            mstore(32, markets.slot)
            v := sload(keccak256(0, 64))
        }
    }
}

// A field the creation check itself reads is exempt; any other read, including a copy of the
// whole element, owes the condition.
contract ReadExempt {
    struct Market {
        uint128 tickSpacing;
        uint128 total;
    }

    /// @custom:read-requires bytes32 id :: markets[id].tickSpacing > 0
    /// @custom:read-exempt tickSpacing
    mapping(bytes32 => Market) internal markets;

    function create(bytes32 id) public {
        markets[id].tickSpacing = 1;
    }

    function ok_check_through_pointer(bytes32 id) public view returns (uint128) {
        Market storage m = markets[id];
        require(m.tickSpacing > 0);
        return m.total;
    }

    function ok_exempt_field(bytes32 id) public view returns (uint128) {
        return markets[id].tickSpacing;
    }

    // expect: read-requires does not hold at this read
    function bad_copy(bytes32 id) public view returns (uint128) {
        Market memory m = markets[id];
        return m.tickSpacing;
    }

    // expect: read-requires does not hold at this read
    function bad_unchecked(bytes32 id) public view returns (uint128) {
        return markets[id].total;
    }
}

// Binders bind index levels outermost first; a read that names fewer levels (or the length of
// an array) owes the condition for every value of the rest.
contract ReadLevels {
    /// @custom:read-requires address a, uint256 k :: allowed[a] && k < 100
    mapping(address => mapping(uint256 => uint256)) internal vals;
    mapping(address => bool) internal allowed;

    /// @custom:read-requires uint256 i :: i < live
    uint256[] internal arr;
    uint256 internal live;

    function set(address a, bool b, uint256 n) public {
        allowed[a] = b;
        live = n;
    }

    // A push reads the length, a read of the whole array.
    // expect: read-requires does not hold at this read
    function bad_push(uint256 n) public {
        arr.push(n);
    }

    function ok_nested(address a, uint256 k) public view returns (uint256) {
        require(allowed[a] && k < 100);
        return vals[a][k];
    }

    // expect: read-requires does not hold at this read
    function bad_nested(address a, uint256 k) public view returns (uint256) {
        require(allowed[a]);
        return vals[a][k];
    }

    function ok_arr(uint256 i) public view returns (uint256) {
        require(i < live);
        return arr[i];
    }

    // expect: read-requires does not hold at this read
    function bad_len() public view returns (uint256) {
        return arr.length;
    }
}

// The hooked variable is declared in a base: reads in the derived contract owe it.
contract HookBase {
    /// @custom:read-requires on
    uint256 internal secret;
    bool internal on;

    function turnOn() public {
        on = true;
    }
}

contract HookDerived is HookBase {
    function ok_after(uint256 x) public view returns (uint256) {
        require(on);
        return secret + x;
    }

    // expect: read-requires does not hold at this read
    function bad_before() public view returns (uint256) {
        return secret;
    }
}
