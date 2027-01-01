//@ filecheck:
//@ normalize-stdout-test: "(?s).+" -> ""
//@ codegen-matrix: standard
//@ run-call: prefix [[1, 2, 3], [4, 5, 6], [7, 8, 9]] => 0x6e0c627900b24bd432fe7b1f713f1b0744091a646a9fe4a65a18dfed21f2949c
//@ run-call: range [[1, 2, 3], [4, 5, 6], [7, 8, 9]], 1, 3 => 0x73940c44034f3b32e68d83ea91ec932d299ebebe68a5fa490026b0ef971c4ba4
//@ run-call: range [[1, 2, 3], [4, 5, 6], [7, 8, 9]], 1, 1 => 0xc5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470
//@ run-call-fail: range [[1, 2, 3], [4, 5, 6], [7, 8, 9]], 0, 4
//@ run-call: nested [[[[1, 2]], [[3, 4]]], [[[-1, -2]], [[5, -6]]]] => 0x3a35dd4064a2e84dd94ef0097e9111b1a16a519cc1d15faac33aec7a336049bc
//@ run-call: mixed [[true, false], [false, true]] => 0x88b2174234b5126326197dad87345303b555d711944820b662d443343c2a7f0c
//@ run-call: validated [[2, 2], [0, 1]] => 0xa6eef7e35abe7026729641147f7915573c7e97b47efa546f5f6e3230263bcb49
//@ run-call-fail: validated [[1, 0], [0, 2]]

// Packing a slice of nested calldata arrays copies each inner array to memory, as packing the
// whole array does, and validates only the elements in the slice.
// CHECK: @module AbiPackedNestedCalldataSlice
contract AbiPackedNestedCalldataSlice {
    enum Choice {
        A,
        B
    }

    function prefix(uint16[3][] calldata values) external pure returns (bytes32) {
        return keccak256(abi.encodePacked(values[:1]));
    }

    function range(uint16[3][] calldata values, uint256 low, uint256 high)
        external
        pure
        returns (bytes32)
    {
        return keccak256(abi.encodePacked(values[low:high]));
    }

    function nested(int16[2][1][2][] calldata values) external pure returns (bytes32) {
        return keccak256(abi.encodePacked(values[1:]));
    }

    function mixed(bool[2][] calldata values) external pure returns (bytes32) {
        return keccak256(abi.encodePacked(uint8(7), values[1:][:1], values[:1]));
    }

    function validated(Choice[2][] calldata values) external pure returns (bytes32) {
        return keccak256(abi.encodePacked(values[1:]));
    }
}
