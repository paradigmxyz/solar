//@ codegen-matrix: standard
//@ compile-flags: --revert-strings debug
//@ run-call-fail: 0x12345678 => 0x08c379a000000000000000000000000000000000000000000000000000000000000000200000000000000000000000000000000000000000000000000000000000000035436f6e747261637420646f6573206e6f7420686176652066616c6c6261636b206e6f7220726563656976652066756e6374696f6e730000000000000000000000
// With debug revert strings, ABI head guards revert with a message, so an empty-revert size
// check can only be the user's. Hoisting it would replace the unknown selector's message.

contract C {
    function a() external payable {
        assembly { if lt(calldatasize(), 100) { revert(0, 0) } }
    }

    function b() external payable {
        assembly { if lt(calldatasize(), 100) { revert(0, 0) } }
    }
}
