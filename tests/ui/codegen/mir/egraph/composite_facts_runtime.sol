//@ codegen-matrix: standard dump
//@[dump] compile-flags: -Ogas -Zdump=mir
//@[dump] filecheck:
//@ run-call: doubled 3 => 6
//@ run-call: doubled 0x8000000000000000000000000000000000000000000000000000000000000000 => 0
//@ run-call: doubled 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff => 0xfffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffe
//@ run-call: squared 3 => 9
//@ run-call: squared 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff => 1
//@ run-call: guarded 255 => 255
//@ run-call: guarded 256 => 0
//@ run-call: guarded 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff => 0
//@ run-call: average 0xfffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffe, 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff => 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff
//@ run-call: average 3, 4 => 4
//@ run-call-fail: average 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff, 0 => 0x
//@ run-call: below 0xffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffde, 0x21 => 7
//@ run-call: below 0, 1 => 7
//@ run-call-fail: below 0, 0 => 0x

// Facts of patterns that use one value twice: masks the facts cover go, and the check of a sum
// against its summand folds. Each call sits at a boundary of the fact it relies on.
contract CompositeFacts {
    function doubled(uint256 x) external pure returns (uint256 r) {
        assembly { r := and(add(x, x), not(1)) }
    }

    function squared(uint256 x) external pure returns (uint256 r) {
        assembly { r := and(mul(x, x), not(2)) }
    }

    function guarded(uint256 x) external pure returns (uint256 r) {
        assembly { r := and(mul(x, lt(x, 256)), 0xff) }
    }

    function average(uint256 a, uint256 b) external pure returns (uint256) {
        require(a < type(uint256).max);
        return ((a & b) + ((a ^ b) >> 1)) + 1;
    }

    // `x < x + y` holds when `y` is nonzero and the sum cannot wrap.
    // CHECK-LABEL: fn @below(
    // CHECK-NOT: add
    // CHECK: {{^}}}{{$}}
    function below(uint256 x, uint256 y) external pure returns (uint256) {
        require(x <= type(uint256).max - 0x21 && y >= 1 && y <= 0x21);
        unchecked {
            if (x < x + y) return 7;
        }
        return 8;
    }
}
