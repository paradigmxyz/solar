pragma solidity ^0.8.20;
// A storage argument is written back after the call, so a callee that may run outside code is
// refused unless that code runs by STATICCALL. A view callee calls out only statically where the
// compiler's analysis passes; here it fails (`_r` is declared view but calls a function that is
// not), so the declaration counts for nothing.
interface IPoke {
    function poke() external;
}

contract StorageArgViewRefused {
    struct S {
        uint256 x;
    }

    mapping(uint256 => S) m;

    function _r(S storage p, IPoke t) internal view returns (uint256) {
        t.poke();
        return p.x;
    }

    // expect: may run outside code
    /// @custom:ensures result == m[0].x
    function bad_view_not_compiled(IPoke t) external returns (uint256 result) {
        return _r(m[0], t);
    }
}
