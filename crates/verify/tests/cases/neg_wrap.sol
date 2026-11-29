// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Unchecked negation wraps only at the type's minimum: path facts that bound x make `-x` the
// plain negation, so a callee's contract instantiated at `-x` meets a spec written over -x.
library NegWrap {
    /// @custom:requires 0 <= x && x <= 1e20
    /// @custom:ensures result == x * x + 1
    function g(int256 x) internal pure returns (int256) {
        return x * x + 1;
    }

    /// @custom:requires -1e20 <= x && x <= 1e20
    /// @custom:ensures x < 0 ==> result == 1e60 / (x * x + 1)
    /// @custom:ensures x >= 0 ==> result == x * x + 1
    function ok_neg(int256 x) internal pure returns (int256) {
        unchecked {
            if (x < 0) return 1e60 / g(-x);
            return g(x);
        }
    }

    /// @custom:ensures result == type(int256).min
    function ok_min_wraps() internal pure returns (int256 result) {
        int256 m = type(int256).min;
        unchecked {
            result = -m;
        }
    }

    /// @custom:ensures result == -x
    function bad_min(int256 x) internal pure returns (int256 result) {
        unchecked {
            result = -x;
        }
    }
}
