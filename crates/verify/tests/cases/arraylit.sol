// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Inline array literals: a fresh memory T[n], T the first element's type.
contract ArrayLit {
    uint16 a0;
    uint16 a1;

    /// @custom:ensures result[0] == a0 && result[1] == a1 && result[2] == 7
    function ok_literal() public view returns (uint16[3] memory result) {
        return [a0, a1, 7];
    }

    /// @custom:ensures result == 2
    function ok_length() public pure returns (uint256 result) {
        uint16[2] memory r = [uint16(1), 2];
        return r.length;
    }

    /// @custom:ensures result == 300
    function ok_literal_first(uint256 i) public pure returns (uint256 result) {
        uint256[3] memory r = [uint256(100), 200, 300];
        require(i == 2);
        return r[i];
    }

    /// @custom:ensures result[1] == 0
    function bad_value() public view returns (uint16[3] memory result) {
        return [a0, a1, 7];
    }

    /// @custom:succeeds-if msg.value == 0
    function bad_out_of_bounds(uint256 i) public pure returns (uint256) {
        uint8[2] memory r = [1, 2];
        return r[i];
    }
}
