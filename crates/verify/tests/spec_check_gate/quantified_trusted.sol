// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Trusted quantified ensures the samples' values do not settle, so each sample asks the solver:
// `holds`'s is true, `fails`'s is false, and the solver decides both at once.
library W {
    /// @custom:requires x <= 1e30
    /// @custom:succeeds-if true
    /// @custom:ensures result >= x && result <= x + 2
    function price(uint256 x) internal pure returns (uint256) {
        if (x == 7) return 9;
        return x + 1;
    }
}

contract Holds {
    /// @custom:trusted
    /// @custom:ensures forall uint256 y :: y <= 1e30 ==> W.price(y) <= y + 2
    function holds() public pure {}
}

contract Fails {
    /// @custom:trusted
    /// @custom:ensures forall uint256 y :: y < 10
    function fails() public pure {}
}
