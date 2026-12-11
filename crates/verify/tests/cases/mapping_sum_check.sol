// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `sum` is proof-only: a `@custom:check` becomes a `require` of code, which cannot use it. Such a
// check is an error of the file, so nothing in it is verified.
contract SumCheck {
    mapping(address => uint256) internal balanceOf;
    uint256 internal total;

    /// @custom:check total == sum(balanceOf)
    function bad_check(address a) public {
        balanceOf[a] = 0;
    }

    function bad_check_stmt(address a) public {
        /// @custom:check total == sum(balanceOf)
        balanceOf[a] = 0;
    }
}
