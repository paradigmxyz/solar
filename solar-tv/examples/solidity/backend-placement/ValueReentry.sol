contract ValueReentry {
    fallback() external payable {
        assembly {
            if eq(calldatasize(), 36) {
                sstore(7, calldataload(4))
                stop()
            }
            mstore(64, 0)
            let requested := gas()
            mstore(0, requested)
            mstore(32, calldataload(0))
            let ok := call(requested, 0x2222, calldataload(32), 0, 64, 0, 0)
            if iszero(ok) { revert(0, 0) }
            stop()
        }
    }
}
