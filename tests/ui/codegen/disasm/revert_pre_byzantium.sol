//@ compile-flags: --evm-version homestead -Zdump=disasm-deploy,disasm-runtime
//@ filecheck:
//@ normalize-stdout-test: "(?s).+" -> ""

// Every target ends reverts in `REVERT`, as solc does; before Byzantium it acts as `INVALID`.
// CHECK-LABEL: ; === {{.*}}:C (deployment) ===
// CHECK-NOT: INVALID
// CHECK: REVERT
// CHECK-LABEL: ; === {{.*}}:C (runtime) ===
// CHECK: REVERT
// CHECK-NOT: INVALID
contract C {
    function f(uint256 x) external pure returns (uint256) {
        require(x != 0, "x is zero");
        return x;
    }
}
