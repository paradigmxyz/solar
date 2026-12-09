pragma solidity ^0.8.20;
// The lengths of dynamic arrays held in struct fields: kept with the struct value through
// pushes, pops, deletes, copies and construction, and a loop that writes one field keeps the
// others (solc's libraries/using_library_structs.sol).
library Lib {
    struct Data { uint a; uint[] b; }
    function set(Data storage _s) public {
        _s.a = 7;
        while (_s.b.length < 20) _s.b.push();
        _s.b[19] = 8;
    }
}

contract StructArrayLen {
    struct S { uint a; uint[] b; uint[] c; }
    S s;
    mapping(string => Lib.Data) data;
    mapping(uint => uint[]) m;
    mapping(uint => S) ms;

    /// @custom:succeeds-if msg.value == 0
    /// @custom:ensures a == 7 && b == 8
    function ok_lib() public returns (uint a, uint b) {
        Lib.set(data["abc"]);
        a = data["abc"].a;
        b = data["abc"].b[19];
    }

    /// @custom:ensures a == 7 && b == 9
    function bad_lib() public returns (uint a, uint b) {
        Lib.set(data["abc"]);
        a = data["abc"].a;
        b = data["abc"].b[19];
    }

    /// @custom:ensures s.b.length == old(s.b.length) + 1 && s.c.length == old(s.c.length)
    /// @custom:ensures s.b[s.b.length - 1] == x
    function ok_push(uint x) public { s.b.push(x); }

    /// @custom:ensures s.b.length == old(s.b.length) + 2
    function bad_push(uint x) public { s.b.push(x); }

    /// @custom:ensures s.c.length == old(s.c.length) + 1
    function bad_push_other(uint x) public { s.b.push(x); }

    /// @custom:ensures s.b.length == old(s.b.length) - 1
    function ok_pop() public { s.b.pop(); }

    /// @custom:ensures ms[k].b.length == old(ms[k].b.length) + 1
    function ok_push_mapped(uint k, uint x) public { ms[k].b.push(x); }

    /// @custom:ensures ms[j].b.length == old(ms[j].b.length)
    function bad_push_mapped(uint k, uint j, uint x) public { ms[k].b.push(x); }

    /// @custom:ensures s.b.length == 0 && s.c.length == 0
    function ok_delete() public { delete s; }

    /// @custom:succeeds-if true
    function bad_pop_after_delete() public { delete s; s.b.pop(); }

    /// @custom:ensures s.b.length == 0 && s.c.length == old(s.c.length)
    function ok_delete_field() public { delete s.b; }

    /// @custom:ensures s.c.length == 0
    function bad_delete_field() public { delete s.b; }

    /// @custom:ensures r == 3
    function ok_mem(uint x) public pure returns (uint r) {
        S memory t = S(x, new uint[](3), new uint[](0));
        r = t.b.length + t.c.length;
    }

    /// @custom:ensures r == 4
    function bad_mem(uint x) public pure returns (uint r) {
        S memory t = S(x, new uint[](3), new uint[](0));
        r = t.b.length;
    }

    /// @custom:ensures r == s.b.length
    function ok_copy() public view returns (uint r) {
        S memory t = s;
        r = t.b.length;
    }

    /// @custom:ensures r == s.c.length
    function bad_copy() public view returns (uint r) {
        S memory t = s;
        r = t.b.length;
    }

    /// @custom:ensures r == t.b.length
    function ok_param(S memory t) public pure returns (uint r) { r = t.b.length; }

    /// @custom:ensures s.b.length == 0
    function bad_untracked(uint k) public { s.b = m[k]; }

    /// @custom:ensures s.a == old(s.a) && s.c.length == old(s.c.length) && s.b.length >= 5
    function ok_frame() public {
        while (s.b.length < 5) s.b.push();
    }

    /// @custom:ensures s.a == old(s.a)
    function bad_frame() public {
        while (s.b.length < 5) {
            s.b.push();
            s.a = s.b.length;
        }
    }

    /// @custom:succeeds-if true
    function ok_index() public {
        while (s.b.length < 5) s.b.push();
        s.b[4] = 1;
    }

    /// @custom:succeeds-if true
    function bad_index() public {
        while (s.b.length < 5) s.b.push();
        s.b[5] = 1;
    }
}

contract StructArrayLenInv {
    /// @custom:invariant b.length <= 3
    struct T { uint[] b; }
    T t;

    function ok_bounded(uint x) public {
        if (t.b.length < 3) t.b.push(x);
    }

    function bad_unbounded(uint x) public {
        t.b.push(x);
    }

    /// @custom:ensures r <= 3
    function ok_read() public view returns (uint r) { r = t.b.length; }
}

interface IHook { function g() external; }

contract StructArrayLenPaths {
    struct S { uint a; uint[] b; uint[] c; }
    S s;

    function pushTwo(uint[] storage x) internal { x.push(1); x.push(2); }

    /// @custom:ensures s.b.length == old(s.b.length) + 2 && s.c.length == old(s.c.length)
    function ok_param_push() public { pushTwo(s.b); }

    /// @custom:ensures s.b.length == old(s.b.length) + 1
    function bad_param_push() public { pushTwo(s.b); }

    /// @custom:ensures s.b.length == old(s.b.length) + 1
    function ok_ptr_push() public {
        uint[] storage p = s.b;
        p.push(3);
    }

    /// @custom:ensures s.c.length == old(s.c.length) + 1 && s.b.length == old(s.b.length)
    function ok_struct_ptr_push() public {
        S storage p = s;
        p.c.push(3);
    }

    /// @custom:ensures s.b.length == old(s.b.length)
    function bad_external(IHook h) public { h.g(); }

    // A pop's new length is out of range on the path where it reverts: that path's fact must
    // not reach the others.
    /// @custom:ensures old(s.b.length) > 0
    function bad_branch_pop(bool c) public returns (uint r) {
        if (c) {
            s.b.pop();
            r = s.b.length;
        }
    }
}

