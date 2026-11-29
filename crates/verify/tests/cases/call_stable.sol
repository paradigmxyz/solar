// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `@custom:call-stable R`: every entry point keeps R from entry to exit, so an external call,
// which can change the state only by running entry points, keeps it too.
interface ICallee {
    function poke() external;
}

/// A library function summarized by its contract that calls out, with no writes of its own.
library Poker {
    /// @custom:ensures true
    function poke(ICallee c) internal {
        c.poke();
    }
}

/// @custom:call-stable counter >= old(counter)
/// @custom:call-stable forall address a :: old(closed[a]) ==> closed[a]
contract CallStable {
    uint256 counter;
    mapping(address => bool) closed;
    uint256 scratch;

    function ok_inc() public {
        require(counter < 2 ** 255);
        counter += 1;
    }

    function ok_close(address a) public {
        closed[a] = true;
    }

    /// @custom:ensures counter >= old(counter)
    /// @custom:ensures old(closed[a]) ==> closed[a]
    function ok_across_call(ICallee c, address a) public {
        c.poke();
        scratch = 1;
    }

    /// A loop whose body calls out carries the relation since the loop's entry.
    /// @custom:ensures old(closed[a]) ==> closed[a]
    function ok_loop(ICallee c, address a, uint256 n) public {
        for (uint256 i = 0; i < n; i++) {
            c.poke();
        }
        scratch = 2;
    }

    /// @custom:ensures old(closed[a]) ==> closed[a]
    function ok_library(ICallee c, address a) public {
        Poker.poke(c);
        scratch = 3;
    }

    // expect: call-stable relation not kept from entry to exit
    function bad_dec() public {
        require(counter > 0);
        counter -= 1;
    }

    // expect: call-stable relation not kept from entry to exit
    function bad_reopen(address a) public {
        closed[a] = false;
    }

    /// Without the relation the call could lower the counter.
    /// @custom:ensures scratch >= old(scratch)
    function bad_other_state(ICallee c) public {
        c.poke();
    }
}

/// Not reflexive: no entry point can keep it, and an external call that runs none would break it.
/// @custom:call-stable counter == old(counter) + 1
contract CallStableBad {
    uint256 counter;

    // expect: call-stable relation must be reflexive
    function bad_any() public {
        counter += 1;
    }
}
