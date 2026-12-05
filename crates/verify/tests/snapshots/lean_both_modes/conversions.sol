// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// Conversions read as solar-verify reads them in a spec: a widening keeps the value, any other
// integer conversion wraps it into the target's range (two's complement for intN).
contract C {
    uint256 big;
    int16 small;

    /// @custom:ensures result == uint8(x)
    function narrow(uint256 x) external pure returns (uint8 result) {
        result = uint8(x);
    }

    /// @custom:ensures result == uint256(x)
    function widen(uint8 x) external pure returns (uint256 result) {
        result = x;
    }

    /// @custom:ensures result == int8(x)
    function narrow_signed(int256 x) external pure returns (int8 result) {
        result = int8(x);
    }

    /// @custom:ensures int16(x) == x && int256(x) == x
    function widen_signed(int8 x) external pure {}

    /// @custom:ensures int16(x) == x
    function unsigned_to_wider_signed(uint8 x) external pure {}

    /// @custom:ensures uint8(x - 1) == (x == 0 ? 255 : x - 1)
    function computed(uint8 x) external pure {}

    /// @custom:ensures int8(-1) == -1 && uint160(address(this)) == uint160(address(this))
    function literal_and_address() external view {}

    /// @custom:ensures int8(small) == int8(old(small))
    function state() external {}

    /// @custom:ensures uint16(uint8(big)) <= 255
    function nested() external view {}
}
