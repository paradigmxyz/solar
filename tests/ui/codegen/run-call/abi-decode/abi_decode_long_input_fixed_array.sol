//@ codegen-matrix: standard
//@ run-call-fail: fixedArray => 0x
//@ run-call-fail: fixedArrayCalldata 0x000000000000000000000000000000000000000000000000000000000000002a => 0x
//@ run-call-fail: structFixedArray => 0x
//@ run-call: scalar => 42
//@ run-call: plain 0x000000000000000000000000000000000000000000000000000000000000002a => 42

// Inline assembly sets the length of an `abi.decode` input so that its end lies at or above
// `2**255`. Like solc, which compares a fixed array's offset with the input end as signed values,
// decoding a static layout with a fixed array reverts; a layout of scalars has no such check.
contract AbiDecodeLongInputFixedArray {
    struct S {
        uint256[1] a;
    }

    function fixedArray() external pure returns (uint256) {
        bytes memory data = new bytes(32);
        assembly {
            mstore(add(data, 32), 42)
            mstore(data, sub(shl(255, 1), 1))
        }
        return abi.decode(data, (uint256[1]))[0];
    }

    function fixedArrayCalldata(bytes calldata d) external pure returns (uint256) {
        bytes calldata data = d;
        assembly {
            data.length := sub(shl(255, 1), 1)
        }
        return abi.decode(data, (uint256[1]))[0];
    }

    function structFixedArray() external pure returns (uint256) {
        bytes memory data = new bytes(32);
        assembly {
            mstore(add(data, 32), 42)
            mstore(data, sub(shl(255, 1), 1))
        }
        return abi.decode(data, (S)).a[0];
    }

    function scalar() external pure returns (uint256) {
        bytes memory data = new bytes(32);
        assembly {
            mstore(add(data, 32), 42)
            mstore(data, sub(shl(255, 1), 1))
        }
        return abi.decode(data, (uint256));
    }

    function plain(bytes memory data) external pure returns (uint256) {
        return abi.decode(data, (uint256[1]))[0];
    }
}
