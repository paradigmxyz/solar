// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

library Lib {
    function combine(uint256 self, uint256 left, uint256 right) internal pure returns (uint256) {
        return self * 100 + left * 10 + right;
    }
}

contract Base {
    function pair(uint256 left, uint256 right) internal pure virtual returns (uint256) {
        return left * 10 + right;
    }
}

contract BaseCtor {
    uint256 public x;
    constructor(uint256 left, uint256 right) {
        x = left * 10 + right;
    }
}

contract NamedBaseCtor is BaseCtor {
    constructor() BaseCtor({right: 1, left: 2}) {}
    /// @custom:ensures r == 21
    function ok_base_ctor() external view returns (uint256 r) {
        r = x;
    }
    /// @custom:ensures r == 12
    function bad_base_ctor() external view returns (uint256 r) {
        r = x;
    }
}

contract NamedArgs is Base {
    using Lib for uint256;
    struct P { uint256 x; uint256 y; }
    modifier checkArgs(uint256 left, uint256 right) {
        require(left == 2 && right == 1);
        _;
    }
    function combine(uint256 left, uint256 right) internal pure returns (uint256) {
        return left * 10 + right;
    }
    /// @custom:ensures r == 21
    function ok_named() external pure returns (uint256 r) {
        r = combine({right: 1, left: 2});
    }
    /// @custom:ensures r == 12
    function bad_named() external pure returns (uint256 r) {
        r = combine({right: 1, left: 2});
    }
    /// @custom:ensures r == 321
    function ok_bound() external pure returns (uint256 r) {
        r = uint256(3).combine({right: 1, left: 2});
    }
    /// @custom:ensures r == 312
    function bad_bound() external pure returns (uint256 r) {
        r = uint256(3).combine({right: 1, left: 2});
    }
    /// @custom:ensures r == 21
    function ok_base() external pure returns (uint256 r) {
        r = Base.pair({right: 1, left: 2});
    }
    /// @custom:ensures r == 21
    function ok_super() external pure returns (uint256 r) {
        r = super.pair({right: 1, left: 2});
    }
    /// @custom:ensures true
    function ok_modifier() external checkArgs({right: 1, left: 2}) {}
    /// Named struct arguments are evaluated in source order and placed by field name.
    /// @custom:ensures p.x == 2 && p.y == 11
    function ok_struct() external pure returns (P memory p) {
        uint256 i = 0;
        p = P({y: (i += 1) + 10, x: (i += 1)});
    }
    /// @custom:ensures p.x == 1 && p.y == 12
    function bad_struct() external pure returns (P memory p) {
        uint256 i = 0;
        p = P({y: (i += 1) + 10, x: (i += 1)});
    }
}
