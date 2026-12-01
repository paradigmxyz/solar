// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

type Packed is uint24;

library PackedMath {
    uint256 internal constant MASK = 0xffff;

    /// @custom:succeeds-if true
    /// @custom:ensures true
    function decode(Packed p) internal pure returns (uint256) {
        uint256 raw = Packed.unwrap(p);
        uint256 exp = raw >> 16;
        uint256 mantissa = raw & MASK;
        return mantissa * (10 ** (exp % 18));
    }
}

contract UdvtPureLink {
    using PackedMath for Packed;

    Packed public cap;

    /// @custom:ensures result == cap.decode()
    function ok_same_decode() external view returns (uint256 result) {
        uint256 a = cap.decode();
        uint256 b = PackedMath.decode(cap);
        /// @custom:assert a == b
        return a;
    }

    /// @custom:ensures result == PackedMath.decode(p) + 1
    function bad_wrong_decode(Packed p) external pure returns (uint256 result) {
        return PackedMath.decode(p);
    }
}
