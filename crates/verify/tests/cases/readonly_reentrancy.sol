// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Static external calls (view/pure high-level calls, low-level staticcall, assembly staticcall)
// and locked external calls cannot mutate storage, but the callee can still reenter view entry
// points of this contract, which assume the contract invariants. The invariants must therefore
// hold before the call (except inside a constructor, where this contract has no runtime code yet).

interface IPeek {
    function peek() external view returns (uint256);
    function poke() external;
}

library StaticLib {
    function inlinePeek(IPeek a) internal view returns (uint256) {
        return a.peek();
    }

    /// @custom:ensures true
    function summaryPeek(IPeek a) internal view returns (uint256) {
        return a.peek();
    }

    function inlineAsmStatic(address a) internal view returns (bool ok) {
        assembly {
            ok := staticcall(gas(), a, 0, 0, 0, 0)
        }
    }
}

/// @custom:invariant x == 0
contract ReadOnlyReentrancy {
    uint256 x;

    // expect: contract invariant must hold before a static external call (read-only reentrancy)
    function bad_view_call(IPeek a) external {
        x = 1;
        a.peek();
        x = 0;
    }

    // expect: contract invariant must hold before a static external call (read-only reentrancy)
    function bad_lowlevel_staticcall(address a) external {
        x = 1;
        (bool ok,) = a.staticcall("");
        ok;
        x = 0;
    }

    // expect: contract invariant must hold before a static external call (read-only reentrancy)
    function bad_asm_staticcall(address a) external {
        x = 1;
        assembly {
            pop(staticcall(gas(), a, 0, 0, 0, 0))
        }
        x = 0;
    }

    // expect: contract invariant must hold before a static external call (read-only reentrancy)
    /// @custom:ensures true
    function bad_internal_contract_static(IPeek a) internal view {
        a.peek();
    }

    // expect: contract invariant must hold before a static external call (read-only reentrancy)
    function bad_lib_inline_static(IPeek a) external {
        x = 1;
        StaticLib.inlinePeek(a);
        x = 0;
    }

    // expect: contract invariant must hold before a static external call (read-only reentrancy)
    function bad_lib_summary_static(IPeek a) external {
        x = 1;
        StaticLib.summaryPeek(a);
        x = 0;
    }

    // expect: contract invariant must hold before a static external call (read-only reentrancy)
    function bad_lib_asm_static(address a) external {
        x = 1;
        StaticLib.inlineAsmStatic(a);
        x = 0;
    }

    /// @custom:requires x == 0
    /// @custom:ensures true
    function ok_internal_contract_static(IPeek a) internal view {
        a.peek();
    }

    /// @custom:ensures result == 0
    function ok_view_reads_invariant() external view returns (uint256) {
        return x;
    }

    function ok_view_call(IPeek a) external view returns (uint256) {
        return a.peek();
    }
}

/// @custom:invariant ready
contract CtorStaticCall {
    bool ready;
    uint256 cached;

    constructor(IPeek a) {
        cached = a.peek();
        ready = true;
    }

    /// @custom:ensures result
    function ok_isReady() external view returns (bool) {
        return ready;
    }
}

/// @custom:reentrancy-guard locked
/// @custom:invariant x == 0
contract LockedReadOnlyReentrancy {
    bool locked;
    uint256 x;

    modifier lock() {
        require(!locked);
        locked = true;
        _;
        locked = false;
    }

    // expect: contract invariant must hold before an external call (read-only reentrancy)
    function bad_locked_breaks_inv(IPeek a) external lock {
        x = 1;
        a.poke();
        x = 0;
    }

    function ok_locked_keeps_inv(IPeek a) external lock {
        a.poke();
    }

    /// @custom:ensures result == 0
    function ok_view() external view returns (uint256) {
        return x;
    }
}
