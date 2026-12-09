// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A rational value goes only into a rational place, and a rational place takes only a rational or
// an integer: everywhere else the solver would convert it, and a sort error would refuse nothing.

/// @custom:ghost mapping(uint256 => uint256) m
contract WriteIndex {
    // The index of an assignment's target is an integer place: `1/2` would be read as 0.
    // expect: a rational value used where no rational goes
    /// @custom:ensures m[0] == 7
    function bad_write_index() public pure {
        /// @custom:ghost m[real(1) / 2] = 7
        uint256 marker = 0;
    }
}

/// @custom:ghost WriteField.S g
contract WriteField {
    struct S {
        uint256 x;
    }

    // A struct field holds no rational.
    // expect: field `x` and the value stored are not both rational
    /// @custom:ensures g.x == 0
    function bad_write_field() public pure {
        /// @custom:ghost g.x = real(1) / 2
        uint256 marker = 0;
    }
}

/// @custom:ghost real r
contract ArrayToReal {
    uint256[] a;

    function push(uint256 v) external {
        a.push(v);
    }

    // expect: real() of a value of type uint256[], which is no integer
    function bad_array_to_real() public view {
        /// @custom:ghost r = real(a)
        uint256 marker = 0;
    }
}

/// @custom:ghost mapping(uint256 => real) mr
contract MapBool {
    // expect: the value stored and its place are not both rational
    function bad_map_bool() public pure {
        /// @custom:ghost mr[0] = true
        uint256 marker = 0;
    }

    // expect: `?:` of a rational and a value that is no number
    /// @custom:ensures (x > 0 ? real(x) / 2 : true) == real(1)
    function bad_ternary_bool(uint256 x) public pure {}

    /// @custom:ensures mr[k] == real(k) / 2
    function ok_map_real(uint256 k) public pure {
        /// @custom:ghost mr[k] = real(k) / 2
        uint256 marker = 0;
    }
}
