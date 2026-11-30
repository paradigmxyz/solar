// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// An inherited public function's contract is proved in the derived contract under the derived
// contract's invariants, so an internal call made there owes those invariants, from inherited
// code too.
contract Base {
    uint256 x;
    uint256 y;

    /// @custom:ensures r
    function g() public view returns (bool r) {
        r = x <= y;
    }

    function breakThenAsk() internal returns (bool) {
        x = 1;
        y = 0;
        return g();
    }
}

/// @custom:invariant x <= y
contract Derived is Base {
    // expect: contract invariant must hold at an internal call of entry point `g`
    function bad_broken_state() public {
        x = 1;
        y = 0;
        bool b = g();
        assert(b);
        x = 0;
    }

    // expect: contract invariant must hold at an internal call of entry point `g`
    function bad_broken_from_base() public {
        bool b = breakThenAsk();
        assert(b);
        x = 0;
    }

    function ok_kept_state() public view {
        bool b = g();
        assert(b);
    }
}
