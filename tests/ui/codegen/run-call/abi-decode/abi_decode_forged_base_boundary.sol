//@ codegen-matrix: standard
//@ run-call-fail: staticFixedArray 0x => 0x
//@ run-call: bytesHead 0x => 0

// Inline assembly moves an `abi.decode` input to just below `2**255`, where the signed end checks
// of the two compilers disagree; see CODEGEN-041 in docs/SOLC_DIVERGENCE.md. solc returns 0 from
// `staticFixedArray` and reverts in `bytesHead`.
contract AbiDecodeForgedBaseBoundary {
    function staticFixedArray(bytes calldata d) external pure returns (uint256) {
        bytes calldata data = d;
        assembly {
            data.offset := sub(shl(255, 1), 40)
            data.length := 64
        }
        (uint256 a, ) = abi.decode(data, (uint256, uint256[1]));
        return a;
    }

    function bytesHead(bytes calldata d) external pure returns (uint256) {
        bytes calldata data = d;
        assembly {
            data.offset := sub(shl(255, 1), 32)
            data.length := 64
        }
        return abi.decode(data, (bytes)).length;
    }
}
