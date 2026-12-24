//@ codegen-matrix: standard opt
//@[opt] compile-flags: -Ogas -Zdump=mir
//@[opt] filecheck: --check-prefix=OPT
//@ run-call: record 7 => 0
//@ run-call: recordTwo 7, 9 => 1, 2, 7

// Storing the array length into another slot keeps the cached length, so `push` reads it once.
contract C {
    mapping(uint256 => uint256) internal index;
    uint256[] internal items;

    // OPT-LABEL: fn @record.body(
    // OPT: sload 1
    // OPT-NOT: sload 1
    // OPT: ret
    function record(uint256 id) public returns (uint256) {
        index[id] = items.length;
        items.push(id);
        return index[id];
    }

    function recordTwo(uint256 a, uint256 b) external returns (uint256, uint256, uint256) {
        record(a);
        record(b);
        return (index[b], items.length, items[0]);
    }
}
