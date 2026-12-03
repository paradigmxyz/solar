//@ codegen-matrix: standard
//@ run-call-fail: bytesLen 0x => 0x
//@ run-call-fail: arrayLen 0x => 0x

// Inline assembly moves an `abi.decode` input below zero so that its end wraps to `100`. The head
// word of the dynamic value is then at an address above the input end, as unsigned values, and
// solc rejects it in the tail check although its signed head check passes.
contract AbiDecodeForgedBaseWrap {
    function bytesLen(bytes calldata d) external pure returns (uint256) {
        bytes calldata data = d;
        assembly {
            data.offset := sub(0, 100)
            data.length := 200
        }
        return abi.decode(data, (bytes)).length;
    }

    function arrayLen(bytes calldata d) external pure returns (uint256) {
        bytes calldata data = d;
        assembly {
            data.offset := sub(0, 100)
            data.length := 200
        }
        return abi.decode(data, (uint256[])).length;
    }
}
