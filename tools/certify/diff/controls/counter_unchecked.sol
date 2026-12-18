// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// Control: the source semantics read a different program (the addition unchecked). It differs
// from tools/certify/examples/counter.sol only on an overflowing increment, which a valid call
// reaches from storage holding a large count; the check must report it.
contract Counter {
    uint256 x;
    function inc(uint256 d) external { unchecked { x += d; } }
    function get() external view returns (uint256) { return x; }
}
