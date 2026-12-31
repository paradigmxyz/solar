//@ codegen-matrix: standard ir
//@[ir] compile-flags: -Ogas -Zdump=evm-ir-runtime-scheduled
//@[mir] filecheck: --check-prefix=MIR
//@[ir] filecheck: --check-prefix=IR
//@[mir] normalize-stdout-test: "(?s).+" -> ""
//@[ir] normalize-stdout-test: "(?s).+" -> ""
//@ run-call: echo 0x68656c6c6f => 0x68656c6c6f
//@ run-call: values => [7, 9]
//@ run-call: afterEcho 0x68656c6c6f => 64
//@ run-call: pointer => true
//@ run-call: stepBack false => 160
//@ run-call: stepBack true => 0
//@ run-call: allocatesAfterHeapReads 0x68656c6c6f => true

// MIR: @module

// An entry whose memory accesses all lie at or above the heap never reads the free memory
// pointer's initial value, so it does not store it. This holds for a pointer that steps back from
// the heap to write the return offset, for one that a helper returns, and for a read of the slot
// that an allocation of the entry stored first. An entry that reads the slot before anything
// stores it starts the pointer, as does a read that steps back below a pointer that may address
// the zero slot, which the entry's floor, 160 here, must answer.

// IR-LABEL: @module HeapAccess_runtime
// IR: function echo
// IR-NOT: push {{[0-9]+}}{{[[:space:]]+}}push 64{{[[:space:]]+}}mstore
// IR: function values
// IR-NOT: push {{[0-9]+}}{{[[:space:]]+}}push 64{{[[:space:]]+}}mstore
// IR: function afterEcho
// IR-NOT: push {{[0-9]+}}{{[[:space:]]+}}push 64{{[[:space:]]+}}mstore
// IR: function pointer
// IR-NEXT: push 128
// IR-NEXT: push 64
// IR-NEXT: mstore
// IR: function stepBack
// IR-NEXT: push 160
// IR-NEXT: push 64
// IR-NEXT: mstore
// IR: function allocatesAfterHeapReads
// IR-NOT: push {{[0-9]+}}{{[[:space:]]+}}push 64{{[[:space:]]+}}mstore
contract HeapAccess {
    uint256[] stored = [7, 9];

    function echo(bytes memory a) external pure returns (bytes memory) {
        return a;
    }

    function values() external view returns (uint256[] memory) {
        return stored;
    }

    function afterEcho(bytes memory a) external pure returns (uint256 used) {
        uint256 start;
        uint256 end;
        assembly {
            start := a
            end := mload(0x40)
        }
        used = end - start;
    }

    function pointer() external pure returns (bool) {
        uint256 before;
        assembly {
            before := mload(0x40)
        }
        bytes memory b = new bytes(1);
        uint256 at;
        assembly {
            at := b
        }
        return at == before;
    }

    function stepBack(bool allocate) external pure returns (uint256 word) {
        bytes memory m;
        if (allocate) m = new bytes(1);
        assembly {
            word := mload(sub(m, 0x20))
        }
    }

    function allocatesAfterHeapReads(bytes memory a) external pure returns (bool) {
        bytes memory c = new bytes(a.length);
        uint256 from;
        uint256 end;
        assembly {
            from := c
            end := mload(0x40)
        }
        return end == from + 32 + ((a.length + 31) / 32) * 32;
    }
}
