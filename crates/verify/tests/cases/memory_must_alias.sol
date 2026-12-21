pragma solidity ^0.8.20;
// A memory local initialized from another memory reference of the same type, where neither name
// is ever assigned as a whole and the local is only the base of member and index accesses, is
// another name for that reference: a write through either name is seen through both.
library L {
    struct Item {
        uint256 len;
        uint256 ptr;
    }

    function shrink(Item memory outer) internal pure returns (uint256) {
        Item memory inner = outer;
        inner.len = 1;
        return outer.len;
    }
}

contract MustAlias {
    modifier twice() {
        _;
        _;
    }

    struct P {
        uint256 x;
        uint256[] ys;
    }

    /// @custom:ensures r == 1
    function ok_local(uint256 v) external pure returns (uint256 r) {
        L.Item memory outer = L.Item(5, v);
        L.Item memory inner = outer;
        inner.len = 1;
        r = outer.len;
    }

    // outer.len reads the 1 written through inner.
    /// @custom:ensures r == 5
    function bad_local(uint256 v) external pure returns (uint256 r) {
        L.Item memory outer = L.Item(5, v);
        L.Item memory inner = outer;
        inner.len = 1;
        r = outer.len;
    }

    /// @custom:ensures r == 7 && v == v
    function ok_reverse(uint256 v) external pure returns (uint256 r) {
        L.Item memory outer = L.Item(5, v);
        L.Item memory inner = outer;
        outer.len = 7;
        r = inner.len;
    }

    // inner.len reads the 7 written through outer.
    /// @custom:ensures r == 5
    function bad_reverse(uint256 v) external pure returns (uint256 r) {
        L.Item memory outer = L.Item(5, v);
        L.Item memory inner = outer;
        outer.len = 7;
        r = inner.len;
    }

    /// The caller's object is written through the second name.
    /// @custom:ensures p.x == 3 && r == 3
    function ok_param(P memory p) public pure returns (uint256 r) {
        P memory q = p;
        q.x = 3;
        r = p.x;
    }

    /// @custom:ensures r == 9
    function ok_array() external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](2);
        uint256[] memory b = a;
        b[1] = 9;
        r = a[1];
    }

    /// The loop writes outer.len through inner.
    /// @custom:ensures r <= 1
    function ok_loop(uint256 n) external pure returns (uint256 r) {
        L.Item memory outer = L.Item(0, 0);
        L.Item memory inner = outer;
        /// @custom:invariant i <= n && outer.len <= 1
        for (uint256 i = 0; i < n; i++) {
            inner.len = 1;
        }
        r = outer.len;
    }

    // The loop writes outer.len through inner: it is 1 after it whenever n > 0.
    /// @custom:ensures r == 0
    function bad_loop(uint256 n) external pure returns (uint256 r) {
        L.Item memory outer = L.Item(0, 0);
        L.Item memory inner = outer;
        /// @custom:invariant i <= n
        for (uint256 i = 0; i < n; i++) {
            inner.len = 1;
        }
        r = outer.len;
    }

    // A library callee writes its argument through a second name.
    /// @custom:ensures r == 5
    function bad_library(uint256 v) external pure returns (uint256 r) {
        L.Item memory it = L.Item(5, v);
        r = L.shrink(it);
    }

    // A callee writes a shared argument through a second name for its parameter.
    /// @custom:ensures r == 5
    function bad_shared_arg(uint256 v, bool c) external pure returns (uint256 r) {
        L.Item memory a = L.Item(5, v);
        L.Item memory b = c ? a : a;
        L.shrink(b);
        r = a.len;
    }

    // A second `_` would run the body again from the parameter as the modifier received it,
    // while the first run wrote it through a second name.
    // expect: `_` runs the function body again
    /// @custom:ensures r == old(p.len) + 1
    function bad_twice(L.Item memory p) private pure twice returns (uint256 r) {
        L.Item memory q = p;
        q.len = q.len + 1;
        r = p.len;
    }

    // The source is assigned anew: the names part, which values do not model.
    // expect: aliased memory is not modelled
    function bad_reassigned(uint256 v) external pure returns (uint256 r) {
        L.Item memory outer = L.Item(5, v);
        L.Item memory inner = outer;
        outer = L.Item(6, v);
        inner.len = 1;
        r = outer.len;
    }

    // The second name is used as a value: a third name for the object escapes.
    /// @custom:ensures r == 5
    function bad_escape(uint256 v) external pure returns (uint256 r) {
        L.Item memory outer = L.Item(5, v);
        L.Item memory inner = outer;
        L.Item memory third = inner;
        third.len = 1;
        r = outer.len;
    }

    // A reference into the object read through the second name is still shared.
    // expect: aliased memory is not modelled
    function bad_inner_ref(P memory p) public pure returns (uint256 r) {
        P memory q = p;
        uint256[] memory ys = q.ys;
        ys[0] = 1;
        r = p.ys[0];
    }
}
