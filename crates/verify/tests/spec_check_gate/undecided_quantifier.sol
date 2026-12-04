// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The ensures of `quantified` is false (`W.price(7)` is 9), but a sample's values do not settle
// it, and the solver answers neither way within its timeout: every sample would ask it again, so
// the spec check must stop asking once the target's solver budget is spent.
library W {
    /// @custom:requires x <= 1e30
    /// @custom:succeeds-if true
    /// @custom:ensures result >= x && result <= x + 2
    function price(uint256 x) internal pure returns (uint256) {
        if (x == 7) return 9;
        return x + 1;
    }
}

contract Undecided {
    /// @custom:trusted
    /// @custom:ensures forall uint256 y :: y <= 1e30 ==> W.price(y) < y + 2
    function quantified() public pure {}
}
