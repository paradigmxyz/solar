// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A spec-only file of nested declarations: a library's struct, enum and user-defined value type.
library HiddenLib {
    struct Hidden {
        uint256 x;
    }

    enum Choice {
        A,
        B
    }

    type Counter is uint256;
}
