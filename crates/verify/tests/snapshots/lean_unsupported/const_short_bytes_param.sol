// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// `K` reaches a `bytes32` parameter, where Solidity right-pads it: no comparison of two widths
// shows that, so the constant itself is refused.
contract C {
    bytes9 constant K = 0x010000000000000000;
    bytes32 constant L = 0x0100000000000000000000000000000000000000000000000000000000000000;

    function pad(bytes32 x) public pure returns (bytes32) {
        return x;
    }

    // expect: constant `K` of type `bytes9`, narrower than `bytes32`
    /// @custom:ensures pad(K) == L
    function f() external pure {}
}
