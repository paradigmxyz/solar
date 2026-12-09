// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

/// The facts of each function's spec: `succeeds_if_nonpayable` for a non-payable function with a
/// succeeds-if conjunct `msg.value == 0`, the environment it reads, and the slots of the mappings
/// it reads, flat and nested.
contract Value {
    uint256 total;
    mapping(address => uint256) balances;
    mapping(address => mapping(address => uint256)) allowances;

    /// @custom:succeeds-if msg.value == 0 && amount <= balances[msg.sender]
    /// @custom:ensures balances[msg.sender] == old(balances[msg.sender]) - amount
    function spend(uint256 amount) external {
        balances[msg.sender] -= amount;
    }

    /// @custom:succeeds-if 0 == msg.value
    /// @custom:ensures result == allowances[owner][msg.sender]
    function allowance(address owner) external view returns (uint256) {
        return allowances[owner][msg.sender];
    }

    /// @custom:succeeds-if msg.value == 0
    /// @custom:ensures total == old(total) + msg.value
    function give() external payable {
        total += msg.value;
    }

    /// @custom:succeeds-if msg.value == 0 || amount == 0
    /// @custom:ensures total == old(total)
    function either(uint256 amount) external {}
}
