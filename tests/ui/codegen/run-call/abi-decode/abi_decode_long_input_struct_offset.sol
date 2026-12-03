//@ codegen-matrix: standard debug
//@[debug] compile-flags: --revert-strings debug
//@ run-call: structLen 0x000000000000000000000000000000000000000000000000ffffffffffffffff => 0
//@ run-call: structLen 0x0000000000000000000000000000000000000000000000010000000000000000 => 0

// Assembly sets the length of an `abi.decode` input to `2**255 - 69`, so the head offset of a
// dynamic struct is bounded only by that length. We accept an offset of `2**64` with and without
// revert strings, where solc rejects it; see CODEGEN-040 in docs/SOLC_DIVERGENCE.md.
contract AbiDecodeLongInputStructOffset {
    struct S {
        bytes b;
    }

    function structLen(bytes calldata data) external pure returns (uint256) {
        bytes calldata input = data;
        assembly {
            input.length := sub(shl(255, 1), 69)
        }
        return abi.decode(input, (S)).b.length;
    }
}
