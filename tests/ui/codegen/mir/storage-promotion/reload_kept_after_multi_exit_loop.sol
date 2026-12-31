//@ codegen-matrix: standard native
//@[native] compile-flags: -Ogas -Zdump=mir-final
//@[native] filecheck:
//@ normalize-stdout-test: "(?s).+" -> ""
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
contract ReloadKeptAfterMultiExitLoop {
    uint256 count = 5;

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

    fallback() external {}
}
