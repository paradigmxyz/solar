//@ codegen-matrix: standard
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@[gas] compile-flags: -Zdump=mir
//@[gas] filecheck:
//@ run-call: balanceSum 0x0000000000000000000000000000000000001234, 0 => 0
//@ run-call: balanceSum 0x0000000000000000000000000000000000001234, 1 => 5
//@ run-call: balanceSum 0x0000000000000000000000000000000000001234, 4 => 22
//@ run-call: balanceSum 0x0000000000000000000000000000000000001234, 0; gas=22500 => 0
//@ run-call-fail: balanceSum 0x0000000000000000000000000000000000001234, 1; gas=22500
//@ run-call: nestedSum 7, [0x0000000000000000000000000000000000001234, 0x0000000000000000000000000000000000005678, 0x0000000000000000000000000000000000001234] => 15
//@ run-call: nestedSum 7, [] => 0
//@ run-call: pairSum 0x0000000000000000000000000000000000001234, [1, 2], [10, 100] => 650
//@ run-call: pairSum 0x0000000000000000000000000000000000001234, [], [] => 0
//@ run-call-fail: pairSum 0x0000000000000000000000000000000000001234, [1, 2], [10] => 0x4e487b710000000000000000000000000000000000000000000000000000000000000032

// The slot hash of a mapping key that the loop does not change, and the read of that slot, move
// behind a copy of the loop's entry test: a call with no iterations does neither.
contract GuardedPreheaderMapping {
    mapping(address => uint256) balance;
    mapping(uint256 => mapping(address => uint256)) nested;
    mapping(address => mapping(uint256 => uint256)) owned;

    constructor() {
        balance[address(0x1234)] = 5;
        nested[7][address(0x1234)] = 5;
        nested[7][address(0x5678)] = 5;
        owned[address(0x1234)][1] = 5;
        owned[address(0x1234)][2] = 6;
    }

    // CHECK-LABEL: fn @balanceSum(
    // CHECK: jumpi
    // CHECK: keccak256
    // CHECK-NEXT: sload
    // CHECK: phi
    // CHECK-NOT: keccak256
    // CHECK-NOT: sload
    function balanceSum(address owner, uint256 n) external view returns (uint256 s) {
        for (uint256 i; i < n; ++i) {
            s += balance[owner] ^ i;
        }
    }

    // The hash of the outer key stays out of the loop, which hashes only the element.
    // CHECK-LABEL: fn @nestedSum(
    // CHECK: jumpi
    // CHECK: keccak256
    // CHECK: phi
    // CHECK: keccak256
    // CHECK-NEXT: sload
    // CHECK-NOT: keccak256
    function nestedSum(uint256 id, address[] calldata to) external view returns (uint256 s) {
        for (uint256 i; i < to.length; ++i) {
            s += nested[id][to[i]];
        }
    }

    // A bounds check before the hash can end the iteration, and the hash has no effect to skip.
    // CHECK-LABEL: fn @pairSum(
    // CHECK: jumpi
    // CHECK: keccak256
    // CHECK: phi
    // CHECK: keccak256
    // CHECK-NEXT: sload
    function pairSum(address owner, uint256[] calldata ids, uint256[] calldata scale)
        external
        view
        returns (uint256 s)
    {
        for (uint256 i; i < ids.length; ++i) {
            s += owned[owner][ids[i]] * scale[i];
        }
    }

    // A trip count near the end of the integers must not overflow the guard's price.
    function hugeBound(uint256 k) external view returns (uint256 s) {
        for (uint256 i; i < 1000000000000000000; ++i) {
            s += balance[address(uint160(k))];
            s += owned[address(0)][k];
        }
    }
}
