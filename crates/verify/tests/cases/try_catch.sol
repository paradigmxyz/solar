// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// Regression tests for:
// 1. try/catch call counters, value transfers, code-existence checks, and catch-all liveness.
// 2. Lexical block scoping and sibling scopes declaring same-named locals with different types.

interface ICallee {
    function ping(uint256 x) external;
    function pay() external payable;
    function read() external view returns (uint256);
}

/// @custom:frame-ghost uint256 path
contract TryCatchSemantics {
    uint256 public counter;

    // Retrying in catch executes two CALLs when the first fails.
    // expect: counterexample
    /// @custom:ensures __calls[t] <= old(__calls[t]) + 1
    function bad_retry_at_most_one(address t) external {
        try ICallee(t).ping(1) {} catch {
            try ICallee(t).ping(1) {} catch {}
        }
    }

    // The catch runs only after a CALL to t.
    // expect: counterexample
    /// @custom:ensures path == 2 ==> __calls[t] == old(__calls[t])
    function bad_catch_no_call(address t) external {
        /// @custom:ghost path = 0
        try ICallee(t).ping(1) {} catch {
            /// @custom:ghost path = 2
            return;
        }
    }

    // A value-carrying CALL still counts in __valuecalls on the catch path.
    // expect: counterexample
    /// @custom:ensures path == 2 ==> __valuecalls[t] == old(__valuecalls[t])
    function bad_catch_no_valuecall(address t) external payable {
        /// @custom:ghost path = 0
        try ICallee(t).pay{value: 1}() {} catch {
            /// @custom:ghost path = 2
            return;
        }
    }

    // On both success and catch, exactly one CALL to t runs and t had code (nonzero).
    /// @custom:ensures __calls[t] == old(__calls[t]) + 1
    /// @custom:ensures t != address(0) && old(t.code.length) > 0
    /// @custom:ensures path == 2 ==> t.code.length > 0 && __calls[t] == old(__calls[t]) + 1
    function ok_try_counts_both_paths(address t) external {
        /// @custom:ghost path = 0
        try ICallee(t).ping(1) {
            /// @custom:ghost path = 1
            return;
        } catch {
            /// @custom:ghost path = 2
            return;
        }
    }

    // Value transfer rolls back on catch while __valuecalls still increments.
    /// @custom:ensures __calls[t] == old(__calls[t]) + 1
    /// @custom:ensures __valuecalls[t] == old(__valuecalls[t]) + 1
    /// @custom:ensures path == 2 ==> address(this).balance == old(address(this).balance)
    function ok_try_value_catch(address t) external payable {
        /// @custom:ghost path = 0
        try ICallee(t).pay{value: 1}() {
            /// @custom:ghost path = 1
            return;
        } catch {
            /// @custom:ghost path = 2
            return;
        }
    }

    // Pre-call argument side effects persist on the catch path.
    /// @custom:ensures path == 2 ==> counter == old(counter) + 1
    function ok_arg_side_effect_in_catch(address t) external {
        /// @custom:ghost path = 0
        try ICallee(t).ping(++counter) {
            /// @custom:ghost path = 1
            return;
        } catch {
            /// @custom:ghost path = 2
            return;
        }
    }

    // A codeless target reverts outside the try.
    // expect: counterexample
    /// @custom:succeeds-if msg.value == 0
    function bad_swallow_no_code(address t) external {
        try ICallee(t).ping(1) {} catch {}
    }

    // With code and a catch-all clause (void return), the try cannot revert.
    /// @custom:succeeds-if msg.value == 0 && t.code.length > 0
    function ok_swallow_with_code(address t) external {
        try ICallee(t).ping(1) {} catch {}
    }

    // Without a catch-all clause, non-Error reverts escape.
    // expect: counterexample
    /// @custom:succeeds-if msg.value == 0 && t.code.length > 0
    function bad_partial_catch(address t) external {
        try ICallee(t).ping(1) {} catch Error(string memory) {}
    }

    // With a return value, malformed return data fails ABI decoding uncaught.
    // expect: counterexample
    /// @custom:succeeds-if msg.value == 0 && t.code.length > 0
    function bad_return_decode_uncaught(address t) external view {
        try ICallee(t).read() returns (uint256) {} catch {}
    }

    // Static calls in try still count in __staticcalls on both paths.
    /// @custom:ensures __staticcalls[t] == old(__staticcalls[t]) + 1
    function ok_try_staticcall_counted(address t) external view {
        try ICallee(t).read() returns (uint256) {} catch {}
    }
}

contract SiblingScopeLocals {
    struct Alpha {
        uint256 x;
    }

    struct Beta {
        uint256 y;
        address z;
    }

    /// @custom:ensures r == 0 || r == 1
    function ok_sibling_structs(bool c, bytes calldata d) external pure returns (uint256 r) {
        if (c) {
            Alpha memory p = abi.decode(d, (Alpha));
            r = p.x == 0 ? 0 : 1;
        } else {
            Beta memory p = abi.decode(d, (Beta));
            r = p.y == 0 ? 0 : 1;
        }
    }

    /// @custom:ensures r == 0 || r == 1
    function ok_sibling_early_returns(bool c, bytes calldata d) external pure returns (uint256 r) {
        if (c) {
            Alpha memory p = abi.decode(d, (Alpha));
            return p.x == 0 ? 0 : 1;
        } else {
            Beta memory p = abi.decode(d, (Beta));
            return p.y == 0 ? 0 : 1;
        }
    }

    /// @custom:ensures result == 5
    function ok_block_shadow_restores() external pure returns (uint256) {
        uint256 x = 5;
        {
            uint256 x = 9;
            assert(x == 9);
        }
        return x;
    }

    // Writes before a shadowing inner declaration still update the outer binding.
    /// @custom:ensures result == 7
    function ok_pre_decl_write_preserved() external pure returns (uint256) {
        uint256 x = 5;
        {
            x = 7;
            uint256 x = 9;
            assert(x == 9);
        }
        return x;
    }
}
