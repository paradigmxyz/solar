// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// A helper called inside a loop that mutates a scalar-field memory struct (e.g., an iterator
// cursor) is supported: the struct is havocked at the loop head and updated on write-back without
// needing a quantified array frame. Structs containing dynamic arrays remain refused.

library CursorLib {
    struct Cursor {
        uint256 idx;
        uint256 limit;
        uint256 acc;
    }

    function next(Cursor memory c) internal pure returns (uint256 item) {
        item = c.idx;
        c.idx += 1;
        c.acc += 1;
    }

    /// @custom:requires c.idx < c.limit
    /// @custom:ensures c.idx == old(c.idx) + 1
    /// @custom:ensures c.limit == old(c.limit)
    /// @custom:ensures c.acc == old(c.acc) + 1
    function nextSummarized(Cursor memory c) internal pure returns (uint256 item) {
        item = c.idx;
        c.idx += 1;
        c.acc += 1;
    }
}

contract LoopMemStruct {
    using CursorLib for CursorLib.Cursor;

    /// @custom:requires n <= 100
    /// @custom:ensures result == n
    function ok_inlined_cursor_loop(uint256 n) external pure returns (uint256 result) {
        CursorLib.Cursor memory c = CursorLib.Cursor({idx: 0, limit: n, acc: 0});
        /// @custom:invariant c.idx <= c.limit
        /// @custom:invariant c.limit == n
        /// @custom:invariant c.acc == c.idx
        /// @custom:decreases c.limit - c.idx
        while (c.idx < c.limit) {
            c.next();
        }
        return c.acc;
    }

    /// @custom:requires n <= 100
    /// @custom:ensures result == n
    function ok_summarized_cursor_loop(uint256 n) external pure returns (uint256 result) {
        CursorLib.Cursor memory c = CursorLib.Cursor({idx: 0, limit: n, acc: 0});
        /// @custom:invariant c.idx <= c.limit
        /// @custom:invariant c.limit == n
        /// @custom:invariant c.acc == c.idx
        /// @custom:decreases c.limit - c.idx
        while (c.idx < c.limit) {
            c.nextSummarized();
        }
        return c.acc;
    }

    // expect: postcondition not satisfied
    /// @custom:requires n > 0 && n <= 100
    /// @custom:ensures result == 0
    function bad_cursor_not_unchanged(uint256 n) external pure returns (uint256 result) {
        CursorLib.Cursor memory c = CursorLib.Cursor({idx: 0, limit: n, acc: 0});
        /// @custom:invariant c.idx <= c.limit
        /// @custom:invariant c.limit == n
        /// @custom:invariant c.acc == c.idx
        /// @custom:decreases c.limit - c.idx
        while (c.idx < c.limit) {
            c.next();
        }
        return c.acc;
    }
}
