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
    uint256 bumps;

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

    function bump() external {
        /// @custom:ghost calls = calls + 5
        bumps += 1;
    }

    // a call of this contract runs in a frame of its own, with its own count
    /// @custom:ensures calls == old(calls) + 1
    function ok_own_frame() external {
        /// @custom:ghost calls = calls + 1
        this.bump();
    }

    /// @custom:ensures calls == old(calls) + 3
    function bad_count(IToken t, address a) external {
        /// @custom:ghost calls = calls + 1
        t.transfer(a, 1);
        /// @custom:ghost calls = calls + 1
        t.transfer(a, 2);
    }
}
