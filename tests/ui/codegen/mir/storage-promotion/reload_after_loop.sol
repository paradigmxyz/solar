//@ codegen-matrix: standard native
//@[native] compile-flags: -Ogas -Zdump=mir-final
//@[native] filecheck:
//@[native] normalize-stdout-test: "(?s).+" -> ""
//@ run-call: counter 0 => 5
//@ run-call: counter 3 => 8
//@ run-call: afterCall 0 => 5
//@ run-call: afterCall 3 => 8
//@ run-call: asmTail 0 => 5
//@ run-call: asmTail 3 => 8
contract ReloadAfterLoop {
    uint256 count = 5;

    // The loop keeps `count` in a temporary and flushes it behind a dirty flag, so both paths
    // into the join hold the loop's value and `return count` reads it from there, not from storage.
    // CHECK-LABEL: fn @counter
    // CHECK: sload 0
    // CHECK-NOT: sload
    function counter(uint256 n) external returns (uint256) {
        for (uint256 i; i < n; ++i) {
            count++;
        }
        return count;
    }

    // The call may write `count`, so the read after it stays a load.
    // CHECK-LABEL: fn @afterCall
    // CHECK: sload 0
    // CHECK: call
    // CHECK: sload 0
    function afterCall(uint256 n) external returns (uint256) {
        for (uint256 i; i < n; ++i) {
            count++;
        }
        (bool ok,) = address(this).call("");
        ok;
        return count;
    }

    // The assembly writes the word the temporary lives in, so the read after it stays a load.
    // CHECK-LABEL: fn @asmTail
    // CHECK: sload 0
    // CHECK: sload 0
    function asmTail(uint256 n) external returns (uint256) {
        for (uint256 i; i < n; ++i) {
            count++;
        }
        assembly {
            mstore(0x80, 0xdead)
        }
        return count;
    }

    fallback() external {}
}
