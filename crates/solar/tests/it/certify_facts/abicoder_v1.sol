// SPDX-License-Identifier: MIT
// A source that asks for ABI coder v1: the compiler decodes with ABI coder v2, so the facts
// refuse it (language version).
pragma solidity ^0.8.0;
pragma abicoder v1;

contract AbicoderV1 {
    address public owner;

    function set(address a) external {
        owner = a;
    }
}
