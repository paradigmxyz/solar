// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A frame ghost belongs to one call frame: reentrant frames have their own, so an external call
// keeps it (an ordinary ghost is havocked by any external call that may reenter).
interface IToken {
    function transfer(address to, uint256 v) external returns (bool);
}

/// @custom:frame-ghost uint256 calls
/// @custom:ghost uint256 shared
contract FrameGhost {
    /// @custom:ensures calls == old(calls) + 2
    function ok_counted(IToken t, address a) external {
        /// @custom:ghost calls = calls + 1
        t.transfer(a, 1);
        /// @custom:ghost calls = calls + 1
        t.transfer(a, 2);
    }

    /// @custom:ensures shared == old(shared) + 2
    function bad_shared(IToken t, address a) external {
        /// @custom:ghost shared = shared + 1
        t.transfer(a, 1);
        /// @custom:ghost shared = shared + 1
        t.transfer(a, 2);
    }

    /// @custom:ensures calls == old(calls) + 3
    function bad_count(IToken t, address a) external {
        /// @custom:ghost calls = calls + 1
        t.transfer(a, 1);
        /// @custom:ghost calls = calls + 1
        t.transfer(a, 2);
    }
}

// A view or pure function writes no storage, but its ghost updates still write ghosts: where a
// function that reaches one is summarized, the call forgets them, as it does a plain write.
/// @custom:frame-ghost uint256 checks
/// @custom:ghost uint256 seen
contract ViewGhostSummary {
    uint256 x;

    function _check() internal view {
        /// @custom:ghost checks = checks + 1
        require(x != 7);
    }

    function _see() internal pure {
        /// @custom:ghost seen = seen + 1
        uint256 y = 1;
        y;
    }

    /// @custom:ensures checks == old(checks) + 1
    function _direct() internal view {
        /// @custom:ghost checks = checks + 1
        require(x != 7);
    }

    /// @custom:ensures checks == old(checks) + 1
    function _nested() internal {
        x = x + 1;
        _check();
    }

    /// @custom:ensures seen == old(seen) + 1
    function _nestedPure() internal view {
        _see();
    }

    /// @custom:ensures checks == old(checks) + 1
    function ok_nested() external {
        _nested();
    }

    /// @custom:ensures false
    function bad_direct() external view {
        _direct();
    }

    /// @custom:ensures false
    function bad_nested() external {
        _nested();
    }

    /// @custom:ensures false
    function bad_nested_pure() external view {
        _nestedPure();
    }
}
