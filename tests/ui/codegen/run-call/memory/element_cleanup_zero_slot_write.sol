//@ codegen-matrix: standard
//@ run-call: direct 0x1ff, 0 => true
//@ run-call: viaCallee 0x1ff, 0, 0x20 => 0

// The empty array lives at the zero slot, which assembly that is not memory-safe may write, so
// reads of its elements keep their masks, also in a callee that never sees the write.
contract ElementCleanupZeroSlotWrite {
    function direct(uint256 v, uint256 i) external pure returns (bool) {
        uint8[] memory a;
        assembly {
            mstore(0x61, v)
        }
        return a[i] == 0;
    }

    function viaCallee(uint256 v, uint256 i, uint256 p) external pure returns (uint256) {
        assembly {
            mstore(add(0x41, p), v)
        }
        return _read(i);
    }

    /// @custom:solar-inline never
    function _read(uint256 i) private pure returns (uint256) {
        uint8[] memory a;
        return a[i];
    }
}
