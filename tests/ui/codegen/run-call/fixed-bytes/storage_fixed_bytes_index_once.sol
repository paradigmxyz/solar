//@ codegen-matrix: standard
//@[mir] filecheck:
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@ run-call: postIncrement => 0x11, 1
//@ run-call: mappingKeys => 0xa1, 2

// Indexing a storage `bytesN` evaluates the receiver's keys and the index once each.
contract C {
    bytes32 data = hex"1122334455667788";
    uint256 idx;
    mapping(uint256 => bytes32) map;
    uint256 calls;

    constructor() {
        map[0] = hex"a0a1a2a3";
        map[1] = hex"b0b1b2b3";
        map[2] = hex"c0c1c2c3";
        map[3] = hex"d0d1d2d3";
    }

    function next() internal returns (uint256) {
        return calls++;
    }

    // CHECK-LABEL: fn @postIncrement
    // CHECK-COUNT-1: checked_add
    // CHECK-NOT: checked_add
    // CHECK: ret
    function postIncrement() external returns (bytes1 b, uint256 i) {
        b = data[idx++];
        i = idx;
    }

    // CHECK-LABEL: fn @mappingKeys
    // CHECK-COUNT-2: icall @next
    // CHECK-NOT: icall @next
    // CHECK: ret
    function mappingKeys() external returns (bytes1 b, uint256 c) {
        b = map[next()][next()];
        c = calls;
    }
}
