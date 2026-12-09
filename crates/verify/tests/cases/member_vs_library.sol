// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A call of an interface member is an external call even where a library function of the same
// name takes that interface as its first parameter (no `using` attaches it). SOUNDNESS: the
// call was taken for the library function, whose summary havocked nothing of the caller.
interface IPoke {
    function poke() external;
}

library Poker {
    /// @custom:ensures true
    function poke(IPoke c) internal {
        c.poke();
    }
}

contract MemberVsLibrary {
    uint256 scratch;

    /// The callee may reenter and change scratch.
    /// @custom:ensures scratch >= old(scratch)
    function bad_member(IPoke c) public {
        c.poke();
    }

    /// @custom:ensures scratch == 1
    function ok_library(IPoke c) public {
        Poker.poke(c);
        scratch = 1;
    }
}
