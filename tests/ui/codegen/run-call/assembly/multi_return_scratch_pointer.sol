//@ codegen-matrix: standard
//@ run-call: f 1, 1000, 4096 => 1005

// `two` returns two words and recursion keeps it out of line. The source stores a pointer at
// scratch word 0x20 and reads through it after the call, which writes no memory. The read has the
// shape of the call's read of its extra result through the buffer pointer at the same word, but
// must stay a read of the source's pointer.

contract MultiReturnScratchPointer {
    function f(uint256 x, uint256 y, uint256 z) external returns (uint256 r) {
        assembly ("memory-safe") {
            function two(a) -> p, q {
                if gt(a, 3) { p, q := two(sub(a, 1)) p := add(p, a) q := add(q, 1) leave }
                sstore(a, add(a, 7))
                p := add(a, 1)
                q := add(a, 2)
            }
            let m := mload(0x40)
            mstore(0x40, add(m, 0x40))
            mstore(add(m, 0x20), y)
            mstore(0x20, m)
            mstore(z, 7)
            let u, v := two(x)
            r := add(add(u, v), mload(add(mload(0x20), 0x20)))
        }
    }
}
