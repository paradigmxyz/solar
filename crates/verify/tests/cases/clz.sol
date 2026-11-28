// SPDX-License-Identifier: MIT
pragma solidity ^0.8.31;

// EIP-7939 count leading zeros, modelled exactly: clz(0) = 256.
library Clz {
    /// @custom:ensures x == 0 ==> result == 256
    /// @custom:ensures x != 0 ==> result < 256 && 2 ** (255 - result) <= x && x < 2 ** (256 - result)
    function ok_clz(uint256 x) internal pure returns (uint256 result) {
        assembly {
            result := clz(x)
        }
    }

    /// @custom:requires b != 0
    /// @custom:ensures result < 128 && b >> result == 1
    function ok_msb(uint128 b) internal pure returns (uint256 result) {
        assembly {
            result := sub(255, clz(b))
        }
    }

    /// @custom:ensures result == 255
    function ok_const() internal pure returns (uint256 result) {
        assembly {
            result := clz(1)
        }
    }

    /// @custom:ensures result < 256
    function bad_zero(uint256 x) internal pure returns (uint256 result) {
        assembly {
            result := clz(x)
        }
    }

    /// @custom:requires b != 0
    /// @custom:ensures result < 127
    function bad_msb(uint128 b) internal pure returns (uint256 result) {
        assembly {
            result := sub(255, clz(b))
        }
    }
}
