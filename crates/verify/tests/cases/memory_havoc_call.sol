pragma solidity ^0.8.20;
// A call whose callee writes a memory argument that may share its memory with other references
// havocs every memory reference of the verified function once it returns, rather than being
// refused, when nothing else can hold a stale copy: no loop or assembly, not under a `_` run,
// a callee with one memory parameter that returns no memory reference. Here the alias is made
// in a modifier argument (`b = a[0]`) and the modifier passes it to a writing callee.
contract MemHavoc {
    function _set(uint256[1] memory part) private pure {
        part[0] = 1;
    }

    function _set2(uint256[1] memory p, uint256[1] memory q) private pure {
        p[0] = 1;
        q[0] = 2;
    }

    function _setr(uint256[1] memory p) private pure returns (uint256[1] memory) {
        p[0] = 1;
        return p;
    }

    modifier touch(uint256[1] memory part) {
        _set(part);
        _;
    }

    modifier touchLoop(uint256[1] memory part, uint256 n) {
        for (uint256 i = 0; i < n; i++) {
            _set(part);
        }
        _;
    }

    modifier touchTwo(uint256[1] memory p, uint256[1] memory q) {
        _set2(p, q);
        _;
    }

    modifier touchRet(uint256[1] memory part) {
        _setr(part);
        _;
    }

    modifier keep() {
        _;
    }

    /// The modifier writes a[0][0] through its argument, an alias of b and a[0].
    /// @custom:ensures r == 2
    function ok_modifier(uint256[1][1] memory a, uint256[1] memory b)
        private
        pure
        touch((b = a[0])[0] == 0 ? b : b)
        returns (uint256 r)
    {
        r = 2;
    }

    /// @custom:ensures r == 3
    function ok_after(uint256[1][1] memory a, uint256[1] memory b, uint256 x)
        private
        pure
        touch(b = a[0])
        returns (uint256 r)
    {
        r = x - x + 3;
    }

    // a[0][0] reads the 1 written through the modifier's argument.
    /// @custom:ensures r == 0
    function bad_read(uint256[1][1] memory a, uint256[1] memory b)
        private
        pure
        touch(b = a[0])
        returns (uint256 r)
    {
        r = a[0][0];
    }

    // The caller's object is written through the modifier's argument.
    /// @custom:ensures a[0][0] == old(a[0][0])
    function bad_stale(uint256[1][1] memory a, uint256[1] memory b) private pure touch(b = a[0]) {}

    // A loop head would keep what the havoc changed.
    // expect: not supported in a loop
    /// @custom:ensures r == 2
    function bad_loop(uint256[1][1] memory a, uint256[1] memory b, uint256 n)
        private
        pure
        touchLoop(b = a[0], n)
        returns (uint256 r)
    {
        r = 2;
    }

    // The callee takes its two memory parameters for distinct objects.
    // expect: may share its memory with another reference
    /// @custom:ensures r == 2
    function bad_two(uint256[1][1] memory a, uint256[1] memory b, uint256[1] memory c)
        private
        pure
        touchTwo(b = a[0], c)
        returns (uint256 r)
    {
        r = 2;
    }

    // The callee returns a new name for the object.
    // expect: may share its memory with another reference
    /// @custom:ensures r == 2
    function bad_returns_ref(uint256[1][1] memory a, uint256[1] memory b)
        private
        pure
        touchRet(b = a[0])
        returns (uint256 r)
    {
        r = 2;
    }

    // Under the outer modifier's `_` its locals are held apart, out of the havoc's reach.
    // expect: may share its memory with another reference
    /// @custom:ensures r == 2
    function bad_under_placeholder(uint256[1][1] memory a, uint256[1] memory b)
        private
        pure
        keep
        touch(b = a[0])
        returns (uint256 r)
    {
        r = 2;
    }
}
