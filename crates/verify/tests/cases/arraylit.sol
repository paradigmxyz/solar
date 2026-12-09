// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Inline array literals: a fresh memory T[n], T the elements' common type, each element
// converted to it.
contract ArrayLit {
    uint16 a0;
    uint16 a1;

    // writes the state, which otherwise stays at its constructor value (zero)
    function set(uint16 x, uint16 y) public {
        a0 = x;
        a1 = y;
    }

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

    /// @custom:succeeds-if true
    function bad_out_of_bounds(uint256 i) public pure returns (uint256) {
        uint8[2] memory r = [1, 2];
        return r[i];
    }

    // a bytes1 element widens to the common bytes2 by padding on the right.
    /// @custom:ensures result == 0x1200
    function ok_bytes_widen() public pure returns (bytes2 result) {
        bytes2[2] memory r = [bytes1(0x12), bytes2(0x3456)];
        return r[0];
    }

    /// @custom:ensures result == 200
    function ok_int_widen() public pure returns (int16 result) {
        int16[2] memory r = [uint8(200), int16(-1)];
        return r[0];
    }

    /// @custom:ensures result == 0x0012
    function bad_bytes_widen() public pure returns (bytes2 result) {
        bytes2[2] memory r = [bytes1(0x12), bytes2(0x3456)];
        return r[0];
    }

    // elements of a reference type are not modelled.
    // expect: unsupported array literal
    function bad_string_elements() public pure returns (uint256) {
        string[2] memory r = ["a", "b"];
        return r.length;
    }
}
