// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// f's check is instrumented at the start of its body, on the line `later` is declared on: the
// instrumented file moves `later`'s column, but it names the same declaration.
contract C {
    /// @custom:check x > 0
    /// @custom:ensures r == x
    function f(uint256 x) external pure returns (uint256 r) { r = x; } /** @custom:ensures r == y + 1 */ function later(uint256 y) external pure returns (uint256 r) { r = y + 1; }
}
