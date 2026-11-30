// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A public function's contract is proved from a state satisfying the contract invariants, so an
// internal call that uses the contract must establish them first.
/// @custom:invariant x <= y
contract EntryCallInvs {
    uint256 x;
    uint256 y;

    /// @custom:ensures r
    function g() public view returns (bool r) {
        r = x <= y;
    }

    // expect: contract invariant must hold at an internal call of entry point `g`
    function bad_broken_state() public {
        x = 1;
        y = 0;
        bool b = g();
        assert(b);
        x = 0;
    }

    function ok_kept_state() public view {
        bool b = g();
        assert(b);
    }
}
