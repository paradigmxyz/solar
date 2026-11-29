//@ codegen-matrix: standard final
//@[final] compile-flags: -Ogas -Zdump=mir
//@[final] filecheck:
//@ run-call: ObjectLengths::total [1, 2], [3] => 4
//@ run-call: ObjectLengths::total [], [] => 1
//@ run-call: ScratchAssembly::total [1, 2], [3] => 4
//@ run-call: LengthAssembly::total [1, 2], 7 => 8
//@ run-call-fail: LengthAssembly::total [1, 2], 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff => 0x4e487b710000000000000000000000000000000000000000000000000000000000000011
//@ run-call: RepointAssembly::total [1, 2], [3] => 4
//@ run-call-fail: RewindAssembly::total => 0x4e487b710000000000000000000000000000000000000000000000000000000000000011

// A dynamic memory object's length is that of an allocation, below `2^64`, so sums of a few
// lengths cannot overflow while only the compiler writes length words.
contract ObjectLengths {
    // CHECK-LABEL: fn @total
    // CHECK-NOT: mstore 32, 17
    // CHECK: ret
    function total(uint256[] memory a, uint256[] memory b) external pure returns (uint256) {
        return a.length + b.length + 1;
    }
}

// Assembly that writes only the scratch words cannot reach a length word.
contract ScratchAssembly {
    // CHECK-LABEL: fn @total
    // CHECK-NOT: mstore 32, 17
    // CHECK: ret
    function total(uint256[] memory a, uint256[] memory b) external pure returns (uint256 sum) {
        assembly ("memory-safe") {
            mstore(0x00, 1)
        }
        return a.length + b.length + 1;
    }
}

// Assembly may write any length, so the checks stay.
contract LengthAssembly {
    // CHECK-LABEL: fn @total
    // CHECK: mstore 32, 17
    function total(uint256[] memory a, uint256 length) external pure returns (uint256) {
        assembly ("memory-safe") {
            mstore(a, length)
        }
        return a.length + 1;
    }
}

// Assembly that points a memory variable elsewhere may make any word its length.
contract RepointAssembly {
    // CHECK-LABEL: fn @total
    // CHECK: mstore 32, 17
    function total(uint256[] memory a, uint256[] memory b) external pure returns (uint256) {
        uint256[] memory c = b;
        assembly ("memory-safe") {
            c := b
        }
        return a.length + c.length + 1;
    }
}

// Assembly that moves the free memory pointer below a live array lets the next allocation
// overwrite its length with an element, so the checks stay.
contract RewindAssembly {
    // CHECK-LABEL: fn @total
    // CHECK: mstore 32, 17
    function total() external pure returns (uint256) {
        uint256[] memory a = new uint256[](1);
        assembly ("memory-safe") {
            mstore(0x40, sub(a, 0x20))
        }
        uint256[] memory b = new uint256[](1);
        b[0] = type(uint256).max;
        return a.length + 1;
    }
}
