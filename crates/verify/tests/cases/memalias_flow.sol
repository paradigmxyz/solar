// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Memory references that come to share memory are refused only where a write may be seen
// through another name: a write before the binding that made two names share, a container
// replacing what it holds, a value read out of memory, a calldata copy and an argument a
// callee keeps to itself share nothing. Every ok_* must verify, every bad_* must fail.
struct P {
    uint256 x;
    uint256 y;
}

struct H {
    P inner;
    uint256 n;
}

library Fresh {
    function first(uint256[] memory a) internal pure returns (uint256[] memory b) {
        b = new uint256[](1);
        b[0] = a[0];
    }

    function same(uint256[] memory a) internal pure returns (uint256[] memory) {
        return a;
    }
}

contract MemAliasFlow {
    modifier twice() {
        _;
        _;
    }

    function make() internal pure returns (P memory p) {
        p.x = 3;
    }

    function bump(P memory p) internal pure {
        p.x += 1;
    }

    function stash(H memory h, P memory p) internal pure {
        h.inner = p;
    }

    function wrap(P memory p) internal pure returns (H memory h) {
        h.inner = p;
        h.n = 1;
    }

    function split(uint256 a) internal pure returns (uint256, uint256) {
        return (a / 2, a % 2);
    }

    // written before it is bound to another reference's memory
    /// @custom:ensures result == 3
    function ok_write_before_bind() public pure returns (uint256 result) {
        P memory r;
        r.x = 1;
        P memory other = make();
        r = other;
        return r.x;
    }

    // written after
    // expect: aliased memory is not modelled
    function bad_write_after_bind() public pure returns (uint256) {
        P memory r;
        P memory other = make();
        r = other;
        r.x = 1;
        return other.x;
    }

    // written before the binding, but in a loop around it
    // expect: aliased memory is not modelled
    function bad_write_in_loop(uint256 n) public pure returns (uint256) {
        P memory r;
        P memory other = make();
        for (uint256 i = 0; i < n; i++) {
            r.x = i;
            r = other;
        }
        return other.x;
    }

    // a modifier that runs the body twice runs the early write after the binding
    // expect: aliased memory is not modelled
    function bad_write_rerun() public pure twice returns (uint256) {
        P memory r;
        P memory other = make();
        r.x = 1;
        r = other;
        return other.x;
    }

    // a container that receives references replaces what it holds, element by element
    /// @custom:ensures result == ps[0].x
    function ok_container_replaces(P[] memory ps) public pure returns (uint256 result) {
        require(ps.length > 1);
        P[] memory held = new P[](2);
        held[0] = ps[0];
        held[1] = ps[1];
        held[0] = ps[0];
        return held[0].x;
    }

    // ... but a write into an object it holds is seen through the other name
    // expect: which may share its memory with another reference
    function bad_container_write_held(P memory p) public pure returns (uint256) {
        P[] memory held = new P[](1);
        held[0] = p;
        held[0].x = 5;
        return p.x;
    }

    // a tuple binds each component to the reference it receives
    // expect: aliased memory is not modelled
    function bad_tuple_bind() public pure returns (uint256) {
        P memory a = P(0, 0);
        P memory b = P(0, 0);
        P memory c = P(0, 0);
        P memory d = P(0, 0);
        (a, b) = (c, d);
        a.x = 1;
        return c.x;
    }

    // value components of a tuple share nothing
    /// @custom:ensures result == 1
    function ok_tuple_values(uint256[2] memory out) public pure returns (uint256 result) {
        P memory r;
        (r.x, out[0]) = split(3);
        r.y = 2;
        return r.x;
    }

    // a struct built from values read out of another holds no reference to it
    /// @custom:ensures result == p.x
    function ok_built_from_values(P memory p) public pure returns (uint256 result) {
        P memory q = P(p.x, p.y);
        bump(q);
        return p.x;
    }

    // a memory copy of calldata is its own object
    /// @custom:ensures result == c.x + 1
    function ok_calldata_copy(P calldata c) external pure returns (uint256 result) {
        require(c.x < 100);
        P memory m = c;
        bump(m);
        return m.x;
    }

    // a callee that keeps its argument to itself lets nothing escape
    /// @custom:ensures result == 5
    function ok_kept_argument() public pure returns (uint256 result) {
        P memory p;
        p.x = 3;
        bump(p);
        p.x += 1;
        return p.x;
    }

    // one that stores it into another reference does
    // expect: which may share its memory with another reference
    function bad_stashed_argument() public pure returns (uint256) {
        H memory h;
        P memory p;
        stash(h, p);
        p.x = 5;
        return h.inner.x;
    }

    // written before a call that may return it binds the result
    /// @custom:ensures result == 7
    function ok_written_before_call_result() public pure returns (uint256 result) {
        uint256[] memory a = new uint256[](1);
        a[0] = 7;
        uint256[] memory b = Fresh.first(a);
        return b[0];
    }

    // written after
    // expect: aliased memory is not modelled
    function bad_written_after_call_result() public pure returns (uint256) {
        uint256[] memory a = new uint256[](1);
        uint256[] memory b = Fresh.same(a);
        a[0] = 7;
        return b[0];
    }

    // a callee that stores its argument into its result: the argument shares memory with the
    // result only once the call returns, and nothing writes either after it
    /// @custom:ensures result == 3
    function ok_returned_holder() public pure returns (uint256 result) {
        P memory p = P(3, 0);
        H memory h = wrap(p);
        return h.inner.x;
    }

    // a callee writing the argument once it shares memory with an earlier call's result
    // expect: aliased memory is not modelled
    function bad_written_after_holder() public pure returns (uint256) {
        P memory p = P(3, 0);
        H memory h = wrap(p);
        bump(p);
        return h.inner.x;
    }

    /// @custom:ensures result.inner.x == p.x
    function wrapSpec(P memory p) internal pure returns (H memory result) {
        result.inner = p;
    }

    function pokeInner(H memory h) internal pure {
        h.inner.x = 9;
    }

    /// @custom:ensures result.n == result.n
    function wrapPoke(P memory p) internal pure returns (H memory result) {
        result.inner = p;
        pokeInner(result);
    }

    // a callee run by its specs that only stores its argument leaves the argument as it was
    /// @custom:ensures result == 3
    function ok_stored_by_summary() public pure returns (uint256 result) {
        P memory p = P(3, 0);
        H memory h = wrapSpec(p);
        h.n;
        return p.x;
    }

    // one that then hands what it stored it in to a call may write it
    /// @custom:ensures result == 3
    function bad_stored_then_written() public pure returns (uint256 result) {
        P memory p = P(3, 0);
        H memory h = wrapPoke(p);
        h.n;
        return p.x;
    }
}
