// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;

/// A spec that reads a mapping inside a struct: its facts name the read in `unclassified`, and
/// the slots of the plain and nested mappings it reads are listed as before.
contract Ledger {
    struct Book {
        uint256 total;
        mapping(address => uint256) owed;
    }

    mapping(address => uint256) plain;
    mapping(address => mapping(address => uint256)) nested;
    Book book;

    /// @custom:ensures book.owed[who] == old(book.owed[who]) + amount
    /// @custom:ensures plain[who] == old(plain[who])
    /// @custom:ensures nested[who][msg.sender] == old(nested[who][msg.sender])
    function owe(address who, uint256 amount) external {
        book.owed[who] += amount;
    }

    /// @custom:ensures plain[who] == old(plain[who]) + amount
    function pay(address who, uint256 amount) external {
        plain[who] += amount;
    }
}
