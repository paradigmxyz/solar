// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    // expect: keccak256 of an argument that is no one ABI word (a dynamic, reference or short bytesN value, or a computed one): not exported
    /// @custom:ensures r == keccak256(abi.encode(b))
    function f(bytes16 b) external pure returns (bytes32 r) {
        r = keccak256(abi.encode(b));
    }
}
