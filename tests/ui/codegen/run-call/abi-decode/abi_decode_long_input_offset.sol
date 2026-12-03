//@ codegen-matrix: standard
// `abi.decode` takes its input end from a calldata slice length that inline assembly can set up
// to `2**255 - 1`, so the head offset of a dynamic value is not bounded by the input and must stay
// below `2**64` as in solc. Like solc, the head check compares the input end as a signed value, so
// an input end of `2**255` or more rejects every offset. With the end just below `2**255`, an
// offset of `2**64 - 1` is accepted; the calldata read it points at is past the end of the
// calldata and yields a zero length.
//@ run-call-fail: bytesLen 0x0000000000000000000000000000000000000000000000000000000000000020 => 0x
//@ run-call-fail: bytesLen 0x000000000000000000000000000000000000000000000000ffffffffffffffff => 0x
//@ run-call-fail: bytesLen 0x0000000000000000000000000000000000000000000000010000000000000000 => 0x
//@ run-call-fail: bytesLen 0x0000000000000000000000000000000100000000000000000000000000000000 => 0x
//@ run-call-fail: arrayLen 0x0000000000000000000000000000000000000000000000000000000000000020 => 0x
//@ run-call-fail: arrayLen 0x000000000000000000000000000000000000000000000000ffffffffffffffff => 0x
//@ run-call-fail: arrayLen 0x0000000000000000000000000000000000000000000000010000000000000000 => 0x
//@ run-call-fail: arrayLen 0x0000000000000000000000000000000100000000000000000000000000000000 => 0x
//@ run-call: bytesLenBelow 0x0000000000000000000000000000000000000000000000000000000000000020 => 0
//@ run-call: bytesLenBelow 0x000000000000000000000000000000000000000000000000ffffffffffffffff => 0
//@ run-call-fail: bytesLenBelow 0x0000000000000000000000000000000000000000000000010000000000000000 => 0x
//@ run-call-fail: bytesLenBoundary 0x0000000000000000000000000000000000000000000000000000000000000020 => 0x
//@ run-call: arrayLenBelow 0x0000000000000000000000000000000000000000000000000000000000000020 => 0
//@ run-call: arrayLenBelow 0x000000000000000000000000000000000000000000000000ffffffffffffffff => 0
//@ run-call-fail: arrayLenBelow 0x0000000000000000000000000000000000000000000000010000000000000000 => 0x
//@ run-call-fail: memBytesLen => 0x

contract AbiDecodeLongInputOffset {
    function bytesLen(bytes calldata data) external pure returns (uint256) {
        bytes calldata input = data;
        assembly {
            input.length := sub(shl(255, 1), 1)
        }
        return abi.decode(input, (bytes)).length;
    }

    function arrayLen(bytes calldata data) external pure returns (uint256) {
        bytes calldata input = data;
        assembly {
            input.length := sub(shl(255, 1), 1)
        }
        return abi.decode(input, (uint256[])).length;
    }

    // The input starts at calldata offset 68, so this length puts its end at `2**255 - 1`.
    function bytesLenBelow(bytes calldata data) external pure returns (uint256) {
        bytes calldata input = data;
        assembly {
            input.length := sub(shl(255, 1), 69)
        }
        return abi.decode(input, (bytes)).length;
    }

    function bytesLenBoundary(bytes calldata data) external pure returns (uint256) {
        bytes calldata input = data;
        assembly {
            input.length := sub(shl(255, 1), 68)
        }
        return abi.decode(input, (bytes)).length;
    }

    function arrayLenBelow(bytes calldata data) external pure returns (uint256) {
        bytes calldata input = data;
        assembly {
            input.length := sub(shl(255, 1), 69)
        }
        return abi.decode(input, (uint256[])).length;
    }

    function memBytesLen() external pure returns (uint256) {
        bytes memory data = new bytes(32);
        assembly {
            mstore(add(data, 32), 32)
            mstore(data, sub(shl(255, 1), 1))
        }
        return abi.decode(data, (bytes)).length;
    }
}
