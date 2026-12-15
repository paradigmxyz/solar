//@ codegen-matrix: standard
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@[gas] compile-flags: -Zdump=mir
//@[gas] filecheck:
//@ run-call: sum 0 => 0
//@ run-call: sum 1 => 5
//@ run-call: sum 8 => 40
//@ run-call: sum 0; gas=22500 => 0
//@ run-call-fail: sum 1; gas=22500
//@ run-call: counted 0 => 0
//@ run-call: counted 3 => 18
//@ run-call: written 0, 0 => 0
//@ run-call: written 4, 1 => 20
//@ run-call: nested 0, 3 => 0
//@ run-call: nested 3, 0 => 0
//@ run-call: nested 2, 3 => 30
//@ run-call: stopped 0 => 0
//@ run-call: stopped 100 => 100

// A loop that may run zero times reads a loop-invariant word only behind a copy of its entry test,
// so a zero-trip call pays no storage read, and a loop that runs pays one.
contract GuardedPreheaderStorage {
    uint256 x = 5;
    mapping(uint256 => uint256) m;

    // The call with no iterations runs out of gas if it reads `x`.
    // CHECK-LABEL: fn @sum(
    // CHECK: jumpi
    // CHECK: sload 0
    // CHECK: phi
    // CHECK-NOT: sload
    function sum(uint256 n) external view returns (uint256 s) {
        for (uint256 i; i < n; ++i) {
            s += x;
        }
    }

    // The counter and the sum, both header values, are read after the loop on both paths to it.
    // CHECK-LABEL: fn @counted(
    // CHECK: jumpi
    // CHECK: sload 0
    // CHECK: phi
    // CHECK-NOT: sload
    function counted(uint256 n) external view returns (uint256) {
        uint256 s;
        uint256 i;
        for (; i < n; ++i) {
            s += x;
        }
        return s + i;
    }

    // A store to a slot the loop computes may write the word it reads.
    // CHECK-LABEL: fn @written(
    // CHECK-NOT: sload
    // CHECK: phi
    // CHECK: sload 0
    // CHECK: sstore
    function written(uint256 n, uint256 k) external returns (uint256 s) {
        for (uint256 i; i < n; ++i) {
            s += x;
            m[i * k] = s;
        }
    }

    // A break before the read can leave the loop without reading `x`.
    // CHECK-LABEL: fn @stopped(
    // CHECK-NOT: sload
    // CHECK: phi
    // CHECK: sload 0
    function stopped(uint256 n) external view returns (uint256 s) {
        for (uint256 i; i < n; ++i) {
            if (s >= 100) break;
            s += x;
        }
    }

    // The inner loop's sum reaches the outer loop's phi through the inner loop's exit.
    // CHECK-LABEL: fn @nested(
    // CHECK: sload 0
    // CHECK: phi
    // CHECK-NOT: sload
    function nested(uint256 n, uint256 k) external view returns (uint256 s) {
        for (uint256 i; i < n; ++i) {
            for (uint256 j; j < k; ++j) {
                s += x;
            }
        }
    }
}
