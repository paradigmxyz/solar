//@ codegen-matrix: standard debug
//@[debug] compile-flags: --revert-strings debug
//@ run-call: structLen 0x000000000000000000000000000000000000000000000000ffffffffffffffff => 0
//@ run-call: structLen 0x0000000000000000000000000000000000000000000000010000000000000000 => 0
//@ run-call: fixedBytesLen 0x0000000000000000000000000000000000000000000000010000000000000000 => 0
//@[mir,gas,size] run-call-fail: structLen 0x8000000000000000000000000000000000000000000000000000000000000000 => 0x
//@[debug] run-call-fail: structLen 0x8000000000000000000000000000000000000000000000000000000000000000 => Error("ABI decoding: invalid tuple offset")
//@[mir,gas,size] run-call-fail: structWrap 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffc000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000 => 0x
//@[debug] run-call-fail: structWrap 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffc000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000 => Error("ABI decoding: invalid tuple offset")
//@[mir,gas,size] run-call-fail: fixedBytesWrap 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffc000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000 => 0x
//@[debug] run-call-fail: fixedBytesWrap 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffc000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000 => Error("ABI decoding: invalid tuple offset")

// Assembly sets the length of an `abi.decode` input, and revert strings must not change which
// inputs are accepted. With the input end at `2**255 - 1`, the head offset of a dynamic struct or
// of a fixed array of dynamic values is bounded only by that length, so we accept an offset of
// `2**64` where solc rejects it; see CODEGEN-037 in docs/SOLC_DIVERGENCE.md.
contract AbiDecodeLongInputRevertStrings {
    struct S {
        bytes b;
    }

    // The input starts at calldata offset 68, so this length puts its end at `2**255 - 1`.
    function structLen(bytes calldata data) external pure returns (uint256) {
        bytes calldata input = data;
        assembly {
            input.length := sub(shl(255, 1), 69)
        }
        return abi.decode(input, (S)).b.length;
    }

    function fixedBytesLen(bytes calldata data) external pure returns (uint256) {
        bytes calldata input = data;
        assembly {
            input.length := sub(shl(255, 1), 69)
        }
        return abi.decode(input, (bytes[2]))[0].length;
    }

    // An offset of `-64` would put the struct at calldata offset 4.
    function structWrap(bytes calldata data) external pure returns (uint256) {
        return abi.decode(data, (S)).b.length;
    }

    // An offset of `-64` would put the array's element heads at calldata offset 4.
    function fixedBytesWrap(bytes calldata data) external pure returns (uint256) {
        return abi.decode(data, (bytes[2]))[0].length;
    }
}
