// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The length of a struct's dynamic array field is part of the struct's value: read from one
// value in code and in a spec, it is the same; a struct built with an array of some length keeps
// that length.
struct Param {
    address token;
    uint256 lltv;
}

struct Market {
    address loanToken;
    Param[] params;
}

contract StructLen {
    /// @custom:ensures result == m.params.length
    function ok_spec_len(Market memory m) public pure returns (uint256 result) {
        return m.params.length;
    }

    /// @custom:ensures result == m.params.length
    function ok_twice(Market memory m) public pure returns (uint256 result) {
        require(m.params.length > 0);
        uint256 a = m.params.length;
        m.loanToken = address(1);
        result = m.params.length;
        assert(a == result);
    }

    /// @custom:ensures result == 3
    function ok_built(address t) public pure returns (uint256 result) {
        Market memory m = Market(t, new Param[](3));
        return m.params.length;
    }

    /// @custom:ensures result == 0
    function ok_zero() public pure returns (uint256 result) {
        Market memory m;
        return m.params.length;
    }

    // equal element values, different lengths: never one struct value
    function ok_lengths_differ() public pure {
        Market memory a = Market(address(0), new Param[](1));
        Market memory b = Market(address(0), new Param[](2));
        assert(a.params.length != b.params.length);
    }

    /// @custom:ensures result == m.params.length + 1
    function bad_len(Market memory m) public pure returns (uint256 result) {
        return m.params.length;
    }
}
