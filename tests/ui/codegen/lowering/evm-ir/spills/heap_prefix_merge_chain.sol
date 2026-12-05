//@ compile-flags: --emit=bin
//@ normalize-stdout-test: "(?s).+" -> ""

// Each merge in the loop body depends on the merge before it through two paths, and the loop
// carries any of them back, so deriving how far the stored pointer reaches before the heap
// revisits the earlier merges on every path. The derivation stops after a few visits per value
// and reserves the whole heap prefix, so this compiles in linear time.
contract HeapPrefixMergeChain {
    function f(uint256 n, uint256 m) external returns (uint256 r) {
        assembly {
            let z := mload(0x40)
            for { let i := 0 } lt(i, n) { i := add(i, 1) } {
                let a := z
                let b1 := add(a, 32)
                let c1 := and(a, not(31))
                a := b1
                if and(shr(1, m), 1) { a := c1 log0(0, 1) }
                let b2 := add(a, 32)
                let c2 := and(a, not(31))
                a := b2
                if and(shr(2, m), 1) { a := c2 log0(0, 2) }
                let b3 := add(a, 32)
                let c3 := and(a, not(31))
                a := b3
                if and(shr(3, m), 1) { a := c3 log0(0, 3) }
                let b4 := add(a, 32)
                let c4 := and(a, not(31))
                a := b4
                if and(shr(4, m), 1) { a := c4 log0(0, 4) }
                let b5 := add(a, 32)
                let c5 := and(a, not(31))
                a := b5
                if and(shr(5, m), 1) { a := c5 log0(0, 5) }
                let b6 := add(a, 32)
                let c6 := and(a, not(31))
                a := b6
                if and(shr(6, m), 1) { a := c6 log0(0, 6) }
                let b7 := add(a, 32)
                let c7 := and(a, not(31))
                a := b7
                if and(shr(7, m), 1) { a := c7 log0(0, 7) }
                let b8 := add(a, 32)
                let c8 := and(a, not(31))
                a := b8
                if and(shr(8, m), 1) { a := c8 log0(0, 8) }
                let b9 := add(a, 32)
                let c9 := and(a, not(31))
                a := b9
                if and(shr(9, m), 1) { a := c9 log0(0, 9) }
                let b10 := add(a, 32)
                let c10 := and(a, not(31))
                a := b10
                if and(shr(10, m), 1) { a := c10 log0(0, 10) }
                let b11 := add(a, 32)
                let c11 := and(a, not(31))
                a := b11
                if and(shr(11, m), 1) { a := c11 log0(0, 11) }
                let b12 := add(a, 32)
                let c12 := and(a, not(31))
                a := b12
                if and(shr(12, m), 1) { a := c12 log0(0, 12) }
                let b13 := add(a, 32)
                let c13 := and(a, not(31))
                a := b13
                if and(shr(13, m), 1) { a := c13 log0(0, 13) }
                let b14 := add(a, 32)
                let c14 := and(a, not(31))
                a := b14
                if and(shr(14, m), 1) { a := c14 log0(0, 14) }
                let b15 := add(a, 32)
                let c15 := and(a, not(31))
                a := b15
                if and(shr(15, m), 1) { a := c15 log0(0, 15) }
                let b16 := add(a, 32)
                let c16 := and(a, not(31))
                a := b16
                if and(shr(16, m), 1) { a := c16 log0(0, 16) }
                let b17 := add(a, 32)
                let c17 := and(a, not(31))
                a := b17
                if and(shr(17, m), 1) { a := c17 log0(0, 17) }
                let b18 := add(a, 32)
                let c18 := and(a, not(31))
                a := b18
                if and(shr(18, m), 1) { a := c18 log0(0, 18) }
                let b19 := add(a, 32)
                let c19 := and(a, not(31))
                a := b19
                if and(shr(19, m), 1) { a := c19 log0(0, 19) }
                let b20 := add(a, 32)
                let c20 := and(a, not(31))
                a := b20
                if and(shr(20, m), 1) { a := c20 log0(0, 20) }
                mstore(a, 1)
                let w := b1
                if and(shr(65, m), 1) { w := c1 log0(0, 101) }
                if and(shr(66, m), 1) { w := c2 log0(0, 102) }
                if and(shr(130, m), 1) { w := b2 log0(0, 102) }
                if and(shr(67, m), 1) { w := c3 log0(0, 103) }
                if and(shr(131, m), 1) { w := b3 log0(0, 103) }
                if and(shr(68, m), 1) { w := c4 log0(0, 104) }
                if and(shr(132, m), 1) { w := b4 log0(0, 104) }
                if and(shr(69, m), 1) { w := c5 log0(0, 105) }
                if and(shr(133, m), 1) { w := b5 log0(0, 105) }
                if and(shr(70, m), 1) { w := c6 log0(0, 106) }
                if and(shr(134, m), 1) { w := b6 log0(0, 106) }
                if and(shr(71, m), 1) { w := c7 log0(0, 107) }
                if and(shr(135, m), 1) { w := b7 log0(0, 107) }
                if and(shr(72, m), 1) { w := c8 log0(0, 108) }
                if and(shr(136, m), 1) { w := b8 log0(0, 108) }
                if and(shr(73, m), 1) { w := c9 log0(0, 109) }
                if and(shr(137, m), 1) { w := b9 log0(0, 109) }
                if and(shr(74, m), 1) { w := c10 log0(0, 110) }
                if and(shr(138, m), 1) { w := b10 log0(0, 110) }
                if and(shr(75, m), 1) { w := c11 log0(0, 111) }
                if and(shr(139, m), 1) { w := b11 log0(0, 111) }
                if and(shr(76, m), 1) { w := c12 log0(0, 112) }
                if and(shr(140, m), 1) { w := b12 log0(0, 112) }
                if and(shr(77, m), 1) { w := c13 log0(0, 113) }
                if and(shr(141, m), 1) { w := b13 log0(0, 113) }
                if and(shr(78, m), 1) { w := c14 log0(0, 114) }
                if and(shr(142, m), 1) { w := b14 log0(0, 114) }
                if and(shr(79, m), 1) { w := c15 log0(0, 115) }
                if and(shr(143, m), 1) { w := b15 log0(0, 115) }
                if and(shr(80, m), 1) { w := c16 log0(0, 116) }
                if and(shr(144, m), 1) { w := b16 log0(0, 116) }
                if and(shr(81, m), 1) { w := c17 log0(0, 117) }
                if and(shr(145, m), 1) { w := b17 log0(0, 117) }
                if and(shr(82, m), 1) { w := c18 log0(0, 118) }
                if and(shr(146, m), 1) { w := b18 log0(0, 118) }
                if and(shr(83, m), 1) { w := c19 log0(0, 119) }
                if and(shr(147, m), 1) { w := b19 log0(0, 119) }
                if and(shr(84, m), 1) { w := c20 log0(0, 120) }
                if and(shr(148, m), 1) { w := b20 log0(0, 120) }
                z := w
            }
            r := z
        }
    }
}
