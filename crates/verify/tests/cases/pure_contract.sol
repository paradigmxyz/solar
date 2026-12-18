// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A spec-level application of a pure function carries its contract where the function is
// proved to return: requires and succeeds-if imply the ensures of the application.
library W {
    /// @custom:requires x <= 1e30
    /// @custom:succeeds-if true
    /// @custom:ensures result >= x && result <= x + 2
    function price(uint256 x) internal pure returns (uint256) {
        if (x == 7) return 9;
        return x + 1;
    }

    /// No succeeds-if: an input on which it reverts has an arbitrary application, so nothing
    /// is carried.
    /// @custom:ensures result > x
    function strict(uint256 x) internal pure returns (uint256) {
        require(x != 3);
        if (x == 7) return 9;
        return x + 1;
    }
}

contract PureContract {
    /// @custom:requires x <= 1e30
    /// @custom:ensures W.price(x) >= x
    function ok_carried(uint256 x) public pure {}

    /// @custom:requires x <= 1e30
    /// @custom:ensures result <= x + 2
    function ok_ghost_value(uint256 x) public pure returns (uint256 result) {
        result = W.price(x);
    }

    /// @custom:ensures forall uint256 y :: y <= 1e30 ==> W.price(y) <= y + 2
    function ok_quantified() public pure {}

    /// Outside the requires nothing is known.
    /// @custom:ensures W.price(x) >= x
    function bad_out_of_range(uint256 x) public pure {}

    /// @custom:ensures W.strict(x) > x
    function bad_no_succeeds(uint256 x) public pure {}
}
