// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A binary operation is computed in its operands' common type: uint16 * uint256 is a uint256
// product, which does not overflow at 16 bits.
contract Widen {
    uint16 fee;
    uint256 constant CBP = 1e12;

    // fee is written after deployment, so no invariant fixes it at 0.
    function setFee(uint16 f) public {
        fee = f;
    }

    /// @custom:succeeds-if true
    /// @custom:ensures result == fee * 1e12
    function ok_wide_product() public view returns (uint256 result) {
        return fee * CBP;
    }

    /// @custom:succeeds-if b < 2 ** 200
    function ok_wide_sum(uint8 a, uint256 b) public pure returns (uint256) {
        require(b < 2 ** 200);
        return a + b;
    }

    /// @custom:succeeds-if b < 2 ** 200
    function ok_wide_ternary(bool c, uint16 a, uint256 b) public pure returns (uint256) {
        require(b < 2 ** 200);
        return (c ? a : b) * 1000;
    }

    /// @custom:ensures result < 65536
    function bad_bound() public view returns (uint256 result) {
        return fee * CBP;
    }

    /// @custom:succeeds-if true
    function bad_overflow(uint16 a, uint256 b) public pure returns (uint256) {
        return a * b;
    }
}
