// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Built-in per-frame call counters: __calls, __staticcalls, __delegatecalls, __valuecalls and
// __callcodes count, per callee, the calls this frame makes. They are frame ghosts: arbitrary at
// entry, kept across external calls (a reentrant frame has its own).
interface IToken {
    function transfer(address to, uint256 x) external returns (bool);
    function balanceOf(address a) external view returns (uint256);
}

contract CallCounters {
    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)]) + 2
    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures forall address a :: a != address(t) ==> __calls[a] == old(__calls[a])
    /// @custom:ensures forall address a :: __valuecalls[a] == old(__valuecalls[a])
    /// @custom:ensures forall address a :: __delegatecalls[a] == old(__delegatecalls[a])
    function ok_two_transfers(IToken t, address to) public {
        t.transfer(to, 1);
        t.balanceOf(to);
        t.transfer(to, 2);
    }

    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)]) + 1
    function bad_count_one(IToken t, address to) public {
        t.transfer(to, 1);
        t.transfer(to, 2);
    }

    /// @custom:ensures __delegatecalls[impl] == old(__delegatecalls[impl]) + 1
    /// @custom:ensures forall address a :: __calls[a] == old(__calls[a])
    function ok_delegate(address impl, bytes calldata data) public {
        (bool ok,) = impl.delegatecall(data);
        require(ok);
    }

    /// @custom:ensures x != 0 ==> __valuecalls[to] == old(__valuecalls[to]) + 1
    /// @custom:ensures x == 0 ==> __valuecalls[to] == old(__valuecalls[to])
    function ok_value(address payable to, uint256 x) public {
        (bool ok,) = to.call{value: x}("");
        require(ok);
    }

    /// @custom:ensures forall address a :: __valuecalls[a] == old(__valuecalls[a])
    function bad_value(address payable to, uint256 x) public {
        to.transfer(x);
    }

    /// @custom:ensures __calls[to] == old(__calls[to]) + 1
    function ok_asm_call(address to) public {
        assembly {
            pop(call(gas(), to, 0, 0, 0, 0, 0))
        }
    }
}

// An internal view function with a contract is replaced by it at the call site: the STATICCALLs
// it makes still bump the caller's counter, through the summary, a caller's summary and a loop.
contract ViewSummaryCounters {
    IToken internal tok;

    /// @custom:ensures tok.balanceOf(a) > 0
    function _positive(address a) internal view {
        require(tok.balanceOf(a) > 0);
    }

    /// @custom:ensures r == a
    function _same(address a) internal pure returns (address r) {
        r = a;
    }

    /// @custom:ensures true
    function _wrapped(address a) internal {
        _positive(a);
    }

    /// @custom:ensures forall address a :: __staticcalls[a] == old(__staticcalls[a])
    function bad_view_summary_no_staticcall(address a) public view {
        _positive(a);
    }

    /// @custom:ensures forall address a :: __staticcalls[a] == old(__staticcalls[a])
    function bad_caller_summary_no_staticcall(address a) public {
        _wrapped(a);
    }

    /// @custom:ensures forall address a :: __staticcalls[a] == old(__staticcalls[a])
    function bad_loop_no_staticcall(address a, uint256 n) public view {
        /// @custom:invariant forall address b :: __staticcalls[b] == old(__staticcalls[b])
        for (uint256 i; i < n; ++i) {
            _positive(a);
        }
    }

    /// @custom:ensures forall address a :: __calls[a] == old(__calls[a])
    /// @custom:ensures forall address a :: __delegatecalls[a] == old(__delegatecalls[a])
    /// @custom:ensures forall address a :: __valuecalls[a] == old(__valuecalls[a])
    function ok_view_summary_other_counters(address a) public view {
        _positive(a);
    }

    /// @custom:ensures forall address a :: __staticcalls[a] == old(__staticcalls[a])
    function ok_pure_summary_no_staticcall(address a) public pure returns (address) {
        return _same(a);
    }
}

// A high-level call with value counts in __valuecalls, its base expression being a call (a
// conversion `I(t)`) or not.
interface IValueSink {
    function f(uint256 x) external payable;
}

contract ValueCallCounters {
    IValueSink internal sink;

    /// @custom:ensures forall address a :: __valuecalls[a] == old(__valuecalls[a])
    function bad_converted_value_call(address t, uint256 v) external payable {
        IValueSink(t).f{value: v}(1);
    }

    /// @custom:ensures forall address a :: __valuecalls[a] == old(__valuecalls[a])
    function bad_stored_value_call(uint256 v) external payable {
        sink.f{value: v}(1);
    }

    /// @custom:ensures __valuecalls[t] == old(__valuecalls[t]) + 1
    function ok_converted_value_call(address t) external payable {
        IValueSink(t).f{value: 1}(1);
    }

    /// @custom:ensures forall address a :: __valuecalls[a] == old(__valuecalls[a])
    function ok_converted_no_value(address t) external {
        IValueSink(t).f(1);
    }
}

// A fact a spec-side call adds (its target has code, its interface's ensures) holds only where
// the call matters: in a ternary's arm, or right of `&&`, `||`, `==>`.
interface IAnswer {
    function f() external view returns (uint256);
}

contract SpecCallGuard {
    /// @custom:ensures result == (x == address(0) ? 0 : IAnswer(x).f())
    /// @custom:ensures x == address(0) ==> result == 5
    function bad_ternary_guard(address x) external view returns (uint256) {
        return x == address(0) ? 0 : IAnswer(x).f();
    }

    /// @custom:ensures x == address(0) || IAnswer(x).f() == result
    /// @custom:ensures x == address(0) ==> result == 5
    function bad_or_guard(address x) external view returns (uint256) {
        return x == address(0) ? 0 : IAnswer(x).f();
    }

    /// @custom:ensures x != address(0) ==> IAnswer(x).f() == result
    /// @custom:ensures x == address(0) ==> result == 5
    function bad_implies_guard(address x) external view returns (uint256) {
        return x == address(0) ? 0 : IAnswer(x).f();
    }

    /// @custom:ensures x != address(0) && IAnswer(x).f() == result || x == address(0) && result == 0
    function ok_guarded(address x) external view returns (uint256) {
        return x == address(0) ? 0 : IAnswer(x).f();
    }

    // unguarded, the call still means the target has code
    /// @custom:ensures IAnswer(x).f() == result
    /// @custom:ensures x != address(0)
    function ok_unguarded_has_code(address x) external view returns (uint256) {
        return IAnswer(x).f();
    }
}

// A library function runs in its caller's frame: the calls it makes count in the caller's
// counters, through its summary too, and its own spec of them carries over.
interface IPull {
    function pull(address from, uint256 v) external returns (bool);
    function peek() external view returns (uint256);
}

library PullLib {
    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)]) + 1
    function pullSpec(IPull t, uint256 v) internal {
        t.pull(address(this), v);
    }

    /// @custom:ensures true
    function pullQuiet(IPull t, uint256 v) internal {
        t.pull(address(this), v);
    }

    /// @custom:ensures true
    function peekQuiet(IPull t) internal view returns (uint256) {
        return t.peek();
    }
}

contract LibraryCallCounters {
    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)])
    function bad_lib_summary_no_call(IPull t, uint256 v) external {
        PullLib.pullSpec(t, v);
    }

    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)]) + 1
    function ok_lib_summary_counts(IPull t, uint256 v) external {
        PullLib.pullSpec(t, v);
    }

    /// @custom:ensures forall address a :: __calls[a] == old(__calls[a])
    function bad_lib_quiet_spec_no_call(IPull t, uint256 v) external {
        PullLib.pullQuiet(t, v);
    }

    /// @custom:ensures forall address a :: __staticcalls[a] == old(__staticcalls[a])
    function bad_lib_view_no_staticcall(IPull t) external view returns (uint256) {
        return PullLib.peekQuiet(t);
    }

    /// @custom:ensures forall address a :: __calls[a] == old(__calls[a])
    function ok_lib_view_no_call(IPull t) external view returns (uint256) {
        return PullLib.peekQuiet(t);
    }
}

// Nested library calls (`C -> OuterLib -> PullLib`), inline library call counter syncing,
// host-state shadowing of library locals, assembly staticcall, and quantified spec-side calls.
library OuterLib {
    function forwardPull(IPull t, uint256 x) internal returns (uint256) {
        PullLib.pullSpec(t, x);
        /// @custom:assert __calls[address(t)] == old(__calls[address(t)]) + 1
        return x;
    }

    function inlinePullCheck(IPull t, uint256 v) internal {
        t.pull(address(this), v);
        /// @custom:assert __calls[address(t)] == old(__calls[address(t)]) + 1
        return;
    }

    /// @custom:ensures true
    function asmStatic(address t) internal view returns (bool ok) {
        assembly {
            ok := staticcall(gas(), t, 0, 0, 0, 0)
        }
    }
}

contract NestedLibAndStaticCounters {
    uint256 public x;

    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)]) + 1
    /// @custom:ensures result == v
    function ok_nested_lib_counts_and_param(IPull t, uint256 v) external returns (uint256) {
        return OuterLib.forwardPull(t, v);
    }

    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)])
    function bad_nested_lib_no_call(IPull t, uint256 v) external {
        OuterLib.forwardPull(t, v);
    }

    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)]) + 1
    function ok_inline_lib_counter_sync(IPull t, uint256 v) external {
        OuterLib.inlinePullCheck(t, v);
    }

    /// @custom:ensures forall address a :: __staticcalls[a] == old(__staticcalls[a])
    function bad_asm_staticcall_summary(address t) external view returns (bool) {
        return OuterLib.asmStatic(t);
    }

    /// @custom:ensures true
    function _nonViewPeek(IPull t) internal returns (uint256) {
        x = 1;
        return t.peek();
    }

    /// @custom:ensures forall address a :: __staticcalls[a] == old(__staticcalls[a])
    function bad_nonview_summary_staticcall(IPull t) external returns (uint256) {
        return _nonViewPeek(t);
    }

    /// @custom:ensures forall uint256 a :: a > 0 ==> IAnswer(t).f() >= 0
    function ok_quant_spec_cond_call(address t) external view {}
}
