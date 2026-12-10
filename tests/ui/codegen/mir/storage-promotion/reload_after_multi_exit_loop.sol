//@ codegen-matrix: standard native
//@[native] compile-flags: -Ogas -Zdump=mir-final
//@[native] filecheck:
//@ normalize-stdout-test: "(?s).+" -> ""
//@ run-call: afterBreak 0 => 5
//@ run-call: afterBreak 2 => 7
//@ run-call: afterBreak 10 => 8
//@ run-call: afterTwoBreaks 0 => 10
//@ run-call: afterTwoBreaks 2 => 14
//@ run-call: afterTwoBreaks 10 => 18
//@ run-call: behindBranch 2, true => 7
//@ run-call: behindBranch 2, false => 8
//@ run-call: breakBehindBranch 10, true => 9
//@ run-call: breakBehindBranch 10, false => 10
//@ run-call-fail: revertExit 10 => Error("x")
//@ run-call: revertExit 5 => 18
contract ReloadAfterMultiExitLoop {
    uint256 count = 5;

    // Both exits flush behind a dirty flag, so the read after their join takes the temporary.
    // CHECK-LABEL: fn @afterBreak
    // CHECK: sload 0
    // CHECK-NOT: sload
    function afterBreak(uint256 n) external returns (uint256) {
        for (uint256 i; i < n; ++i) {
            if (i == 3) break;
            count++;
        }
        return count;
    }

    // CHECK-LABEL: fn @afterTwoBreaks
    // CHECK: sload 0
    // CHECK-NOT: sload
    function afterTwoBreaks(uint256 n) external returns (uint256) {
        for (uint256 i; i < n; ++i) {
            count++;
            if (i == 3) break;
            if (i == 5) break;
        }
        return count * 2;
    }

    // The first read sits behind a branch.
    // CHECK-LABEL: fn @behindBranch
    // CHECK: sload 0
    // CHECK-NOT: sload
    function behindBranch(uint256 n, bool b) external returns (uint256 r) {
        for (uint256 i; i < n; ++i) {
            count++;
        }
        r = b ? count : count + 1;
    }

    // The same with a second exit.
    // CHECK-LABEL: fn @breakBehindBranch
    // CHECK: sload 0
    // CHECK-NOT: sload
    function breakBehindBranch(uint256 n, bool b) external returns (uint256 r) {
        for (uint256 i; i < n; ++i) {
            count++;
            if (i == 3) break;
        }
        r = b ? count : count + 1;
    }

    // The revert exit does not flush, so the join after the clean exits is the only one forwarded.
    // CHECK-LABEL: fn @revertExit
    // CHECK: sload 0
    // CHECK-NOT: sload
    function revertExit(uint256 n) external returns (uint256) {
        for (uint256 i; i < n; ++i) {
            count++;
            if (i == 7) revert("x");
            if (i == 3 && n == 5) break;
        }
        return count * 2;
    }

    fallback() external {}
}
