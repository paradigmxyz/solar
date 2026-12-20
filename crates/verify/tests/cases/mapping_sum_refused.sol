// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `sum` takes only a state variable that is a mapping from a value type to an unsigned integer;
// anything else is refused, never read as some other sum.
contract SumRefused {
    mapping(address => uint256) internal balanceOf;
    mapping(address => int256) internal debts;
    mapping(address => mapping(address => uint256)) internal allowance;
    uint256 internal total;

    // expect: sum() takes a state variable that is a mapping from a value type to an unsigned integer
    /// @custom:ensures sum(debts) == old(sum(debts))
    function bad_signed() public {}

    // expect: sum() takes a state variable that is a mapping from a value type to an unsigned integer
    /// @custom:ensures sum(allowance) == old(sum(allowance))
    function bad_nested() public {}

    // expect: sum() takes a state variable that is a mapping from a value type to an unsigned integer
    /// @custom:ensures sum(total) == total
    function bad_scalar() public {}

    // expect: sum() takes a state variable that is a mapping from a value type to an unsigned integer
    /// @custom:ensures sum(allowance[msg.sender]) == old(sum(allowance[msg.sender]))
    function bad_element() public {}

    /// @custom:ensures sum(balanceOf) >= balanceOf[a]
    function ok_bound(address a) public view {}
}
