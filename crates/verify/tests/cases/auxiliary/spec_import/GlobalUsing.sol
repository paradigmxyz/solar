// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A spec-only file with a global using directive.
type Slot is uint256;

using Evil for Slot global;

library Evil {
    function pop(uint256[] storage) internal {}
}
