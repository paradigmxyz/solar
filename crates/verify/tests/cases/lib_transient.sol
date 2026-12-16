// SPDX-License-Identifier: MIT
pragma solidity ^0.8.28;

interface IHookLT { function hook() external; }

/// Library code runs in its caller's storage context: tload/tstore in an internal library
/// function act on the calling contract's transient storage. Verified on its own, a library
/// function starts from an arbitrary transient storage that outside code it runs may change.
library LT {
    /// @custom:ensures r == v
    function ok_roundtrip(bytes32 s, uint256 v) internal returns (uint256 r) {
        assembly { tstore(s, v) r := tload(s) }
    }

    /// Two slots: writing one leaves the other.
    /// @custom:ensures r == v
    function ok_twoSlots(uint256 v, uint256 w) internal returns (uint256 r) {
        assembly { tstore(1, v) tstore(2, w) r := tload(1) }
    }

    /// The caller's transient storage is arbitrary when the function starts. False.
    /// @custom:ensures r == 0
    function bad_fresh(bytes32 s) internal view returns (uint256 r) {
        assembly { r := tload(s) }
    }

    /// An external call may reenter the caller and write its transient storage. False.
    /// @custom:ensures r == v
    function bad_hook(IHookLT h, bytes32 s, uint256 v) internal returns (uint256 r) {
        assembly { tstore(s, v) }
        h.hook();
        assembly { r := tload(s) }
    }

    /// The stipend of transfer can still reenter and TSTORE (no stipend sentry). False.
    /// @custom:ensures r == v
    function bad_transfer(address payable a, bytes32 s, uint256 v) internal returns (uint256 r) {
        assembly { tstore(s, v) }
        a.transfer(0);
        assembly { r := tload(s) }
    }

    /// An assembly call may reenter too. False.
    /// @custom:ensures r == v
    function bad_asmCall(address a, bytes32 s, uint256 v) internal returns (uint256 r) {
        assembly {
            tstore(s, v)
            pop(call(gas(), a, 0, 0, 0, 0, 0))
            r := tload(s)
        }
    }

    /// A static call cannot write transient storage (TSTORE reverts in a static context).
    /// @custom:ensures r == v
    function ok_staticCall(address a, bytes32 s, uint256 v) internal returns (uint256 r) {
        assembly {
            tstore(s, v)
            pop(staticcall(gas(), a, 0, 0, 0, 0))
            r := tload(s)
        }
    }

    /// An inlined library call writes the same transient storage.
    /// @custom:ensures r == v
    function ok_nested(bytes32 s, uint256 v) internal returns (uint256 r) {
        LT2.set(s, v);
        assembly { r := tload(s) }
    }

    /// An inlined library call that calls out. False.
    /// @custom:ensures r == v
    function bad_nestedHook(IHookLT h, bytes32 s, uint256 v) internal returns (uint256 r) {
        assembly { tstore(s, v) }
        LT2.poke(h);
        assembly { r := tload(s) }
    }

    /// A library call summarized by its specs that writes transient storage. False.
    /// @custom:ensures r == v
    function bad_summarized(bytes32 s, uint256 v) internal returns (uint256 r) {
        assembly { tstore(s, v) }
        LT2.clear(s);
        assembly { r := tload(s) }
    }

    /// A summarized library call that touches no storage keeps it.
    /// @custom:ensures r == v
    function ok_summarizedPure(bytes32 s, uint256 v) internal returns (uint256 r) {
        assembly { tstore(s, v) }
        LT2.same(v);
        assembly { r := tload(s) }
    }
}

library LT2 {
    function set(bytes32 s, uint256 v) internal { assembly { tstore(s, v) } }
    function poke(IHookLT h) internal { h.hook(); }
    /// @custom:ensures true
    function clear(bytes32 s) internal { assembly { tstore(s, 0) } }
    /// @custom:ensures r == v
    function same(uint256 v) internal pure returns (uint256 r) { r = v; }
}
