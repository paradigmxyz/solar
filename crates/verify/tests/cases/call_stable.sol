// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `@custom:call-stable R`: every entry point keeps R from entry to exit, so an external call,
// which can change the state only by running entry points, keeps it too.
interface ICallee {
    function poke() external;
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
