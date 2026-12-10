//@ codegen-matrix: standard native
//@[native] compile-flags: -Ogas -Zdump=mir-final
//@[native] filecheck:
//@[native] normalize-stdout-test: "(?s).+" -> ""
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
//@ run-call: bypassed 2, true => 7
//@ run-call: bypassed 2, false => 5
//@ run-call: callOnOnePath 10, true => 9
//@ run-call: callOnOnePath 10, false => 9
//@ run-call: asmOnOnePath 10, true => 9
//@ run-call: asmOnOnePath 10, false => 9
//@ run-call: writeOnOnePath 10, 0 => 100
//@ run-call: writeOnOnePath 10, 1 => 9
//@ run-call: laterLoop 10, 3 => 42
//@ run-call: laterLoop 2, 0 => 7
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

    // The join has a predecessor that skips the loop, so its read stays a load.
    // CHECK-LABEL: fn @bypassed
    // CHECK: sload 0
    // CHECK: sload 0
    function bypassed(uint256 n, bool flag) external returns (uint256) {
        if (flag) {
            for (uint256 i; i < n; ++i) {
                count++;
            }
        }
        return count;
    }

    // The call may write `count`, so the read at the join stays a load.
    // CHECK-LABEL: fn @callOnOnePath
    // CHECK: sload 0
    // CHECK: call
    // CHECK: sload 0
    function callOnOnePath(uint256 n, bool flag) external returns (uint256) {
        for (uint256 i; i < n; ++i) {
            count++;
            if (i == 3) break;
        }
        if (flag) {
            (bool ok,) = address(this).call("");
            ok;
        }
        return count;
    }

    // The assembly writes the word the temporary lives in on one path, so the read at the join
    // stays a load.
    // CHECK-LABEL: fn @asmOnOnePath
    // CHECK: sload 0
    // CHECK: sload 0
    function asmOnOnePath(uint256 n, bool flag) external returns (uint256) {
        for (uint256 i; i < n; ++i) {
            count++;
            if (i == 3) break;
        }
        if (flag) {
            assembly {
                mstore(0x80, 0xdead)
            }
        }
        return count;
    }

    // The write may hit `count`, so the read at the join stays a load.
    // CHECK-LABEL: fn @writeOnOnePath
    // CHECK: sload 0
    // CHECK: sstore
    // CHECK: sload 0
    function writeOnOnePath(uint256 n, uint256 slot) external returns (uint256) {
        for (uint256 i; i < n; ++i) {
            count++;
            if (i == 3) break;
        }
        if (slot != 1) {
            assembly {
                sstore(slot, 100)
            }
        }
        return count;
    }

    // The second loop writes `count` and has its own header, so reads in it stay loads.
    // CHECK-LABEL: fn @laterLoop
    // CHECK: sload 0
    // CHECK: sload 0
    function laterLoop(uint256 n, uint256 m) external returns (uint256 r) {
        for (uint256 i; i < n; ++i) {
            count++;
            if (i == 3) break;
        }
        for (uint256 j; j < m; ++j) {
            r += count;
            count += 1;
            if (r == 12345) address(this).call("");
        }
        r += count;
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
