//@ codegen-matrix: standard
//@ run-call: bytesHead 0x => 0

// Inline assembly moves an `abi.decode` input to just below `2**255`, where the signed head checks
// of the two compilers disagree; see CODEGEN-037 in docs/SOLC_DIVERGENCE.md. solc reverts.
contract AbiDecodeForgedBaseBoundary {
    function bytesHead(bytes calldata d) external pure returns (uint256) {
        bytes calldata data = d;
        assembly {
            data.offset := sub(shl(255, 1), 32)
            data.length := 64
        }
        return abi.decode(data, (bytes)).length;
    }
}
