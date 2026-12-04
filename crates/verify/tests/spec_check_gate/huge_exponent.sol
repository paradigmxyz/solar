// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A `uint24` sample can be 16777215, and a spec check substitutes it into the spec: `2 ** s` and
// `1 << s` must not be written to the solver as literals with millions of digits.
contract HugeExponent {
    /// @custom:trusted
    /// @custom:ensures 2 ** s >= 1
    function pow(uint24 s) public pure {}

    /// @custom:trusted
    /// @custom:ensures (1 << s) < 2 ** 256
    function shl(uint24 s) public pure {}
}
