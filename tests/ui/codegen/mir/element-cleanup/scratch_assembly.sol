//@ codegen-matrix: standard opt
//@[opt] compile-flags: -Ogas -Zdump=mir
//@[opt] filecheck:
//@[opt] normalize-stdout-test: "(?s).+" -> ""
//@ run-call: scratch 2, 1 => 0

// Assembly that writes only the scratch words cannot reach an array, so the array's element read
// keeps no mask.
contract ScratchAssembly {
    // CHECK-LABEL: fn @scratch(
    // CHECK-NOT: and {{v[0-9]+}}, 255
    // CHECK: ret
    function scratch(uint256 n, uint256 i) external pure returns (uint256) {
        uint8[] memory a = new uint8[](n);
        assembly ("memory-safe") {
            mstore(0, n)
        }
        return a[i];
    }
}
