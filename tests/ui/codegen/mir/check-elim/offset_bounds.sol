//@ codegen-matrix: standard dump
//@[dump] compile-flags: -Ogas -Zdump=mir
//@[dump] filecheck:
//@ run-call: copyHigh => 0x00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000f4f1833d
//@ run-call: copyAt 2 => 0x0000613d37d50000000000000000000000000000000000000000000000000000000000000002

// The fast copy uses calldata's stable size. With a constant offset, the fast copy's wrap guard
// compares two offsets from one base and folds, so the fallback loop is gone. With a variable
// offset, the fallback loop keeps its length load and bounds check when alias analysis cannot
// prove that indexed stores miss the header.
contract OffsetBounds {
    // CHECK-LABEL: fn @copyHigh(
    // CHECK: calldatacopy
    // CHECK-NOT: mstore8
    // CHECK: {{^}}}{{$}}
    function copyHigh() external pure returns (bytes memory d) {
        uint256 n = msg.data.length;
        d = new bytes(n + 64);
        for (uint256 k; k < n; ++k) {
            d[64 + k] = msg.data[k];
        }
    }

    // CHECK-LABEL: fn @copyAt(
    // CHECK: calldatacopy
    // CHECK: = byte 0,
    // CHECK: [[LENGTH:v[0-9]+]] = mload
    // CHECK-NEXT: {{v[0-9]+}} = lt {{v[0-9]+}}, [[LENGTH]]
    // CHECK-NEXT: jumpi
    // CHECK: mstore 32, 50
    // CHECK: {{^}}}{{$}}
    function copyAt(uint256 o) external pure returns (bytes memory d) {
        uint256 n = msg.data.length;
        d = new bytes(n + o);
        for (uint256 k; k < n; ++k) {
            d[o + k] = msg.data[k];
        }
    }
}
