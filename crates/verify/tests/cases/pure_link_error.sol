// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Pure-call linking through a require with a custom error, and a recursive function whose
// measure is proved may take its own succeeds-if at the recursive call.
library Tk {
    error TooBig();

    /// @custom:requires x > -1e30 && x < 1e30
    /// @custom:succeeds-if true
    /// @custom:ensures result >= 1
    /// @custom:decreases x < 0 ? 1 : 0
    function wExp(int256 x) internal pure returns (uint256 result) {
        unchecked {
            if (x < 0) {
                return 1e36 / wExp(-x) + 1;
            }
            return uint256(x) + 1;
        }
    }

    // without a measure the recursive call may not return
    /// @custom:requires x > -1e30 && x < 1e30
    /// @custom:succeeds-if true
    /// @custom:ensures result >= 1
    function bad_unmeasured(int256 x) internal pure returns (uint256 result) {
        unchecked {
            if (x < 0) {
                return 1e36 / bad_unmeasured(-x) + 1;
            }
            return uint256(x) + 1;
        }
    }

    function price(uint256 t) internal pure returns (uint256) {
        require(t <= 6744, TooBig());
        unchecked {
            return wExp(int256(t) - 3372) * 2;
        }
    }
}

contract TkUse {
    /// @custom:ensures result == Tk.price(t)
    function ok_link_custom_error(uint256 t) public pure returns (uint256 result) {
        return Tk.price(t);
    }
}
