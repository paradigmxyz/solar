// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Constant-base `10 ** e` with a symbolic exponent `e`: exact for `0 <= e <= 77` (`10^77 < 2^256`)
// and known to be `>= 2^256` for `e >= 78`, in both code and specs without `@custom:assume`.

contract Pow10 {
    /// @custom:succeeds-if msg.value == 0 && e < 78
    /// @custom:ensures e < 78
    /// @custom:ensures result == 10 ** e
    /// @custom:ensures result >= 1
    function ok_checked_pow10(uint8 e) external pure returns (uint256) {
        return 10 ** e;
    }

    /// @custom:ensures result == a / (10 ** e)
    /// @custom:ensures e < 78
    function ok_scale_down(uint256 a, uint8 e) external pure returns (uint256) {
        return a / (10 ** e);
    }

    /// @custom:succeeds-if msg.value == 0 && (e < 78 || a == 0)
    /// @custom:ensures a == 0 ==> result == 0
    /// @custom:ensures a > 0 ==> e < 78 && result == a / (10 ** e)
    function ok_early_zero_then_pow10(uint256 a, uint8 e) external pure returns (uint256) {
        if (a == 0) return 0;
        return a / (10 ** e);
    }

    /// @custom:ensures result == (m * (10 ** e)) % (2 ** 256)
    /// @custom:ensures e <= 70 ==> result == m * (10 ** e)
    function ok_unchecked_mul_pow10(uint16 m, uint8 e) external pure returns (uint256) {
        unchecked {
            return uint256(m) * (10 ** e);
        }
    }

    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if msg.value == 0 && e <= 78
    function bad_succeeds_at_78(uint8 e) external pure returns (uint256) {
        return 10 ** e;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 0
    function bad_unchecked_78_not_zero() external pure returns (uint256) {
        uint8 e = 78;
        unchecked {
            return 10 ** e;
        }
    }

    // expect: postcondition not satisfied
    /// @custom:ensures result == 10 ** (e + 1)
    function bad_wrong_exponent(uint8 e) external pure returns (uint256) {
        require(e < 77);
        return 10 ** e;
    }
}
