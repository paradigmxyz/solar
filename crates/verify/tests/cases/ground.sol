// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Grounded queries: an obligation that needs the quantified invariants only at the keys the
// function touches is proved from those instances, without the quantifiers.
/// @custom:invariant forall address a :: bal[a] <= total
/// @custom:invariant forall address a, address b :: allow[a][b] <= total
contract Ground {
    mapping(address => uint256) bal;
    mapping(address => mapping(address => uint256)) allow;
    uint256 total;

    /// @custom:ensures bal[from] + bal[to] <= 2 * total
    function ok_move(address from, address to, uint256 x) public {
        require(from != to && bal[from] >= x);
        bal[from] -= x;
        bal[to] += x;
        require(bal[to] <= total);
    }

    // Total is written, so no invariant fixes it at its constructor value.
    function ok_grow(uint256 x) public {
        total += x;
    }

    /// @custom:ensures result <= total
    function ok_read(address a, address b) public view returns (uint256 result) {
        result = allow[a][b];
    }

    /// @custom:ensures result < total
    function bad_read(address a, address b) public view returns (uint256 result) {
        result = allow[a][b];
    }
}
