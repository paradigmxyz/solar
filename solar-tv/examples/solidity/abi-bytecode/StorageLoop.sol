contract StorageLoop {
    fallback() external {
        assembly {
            let count := calldataload(0)
            let delta := calldataload(32)
            for { let i := 0 } lt(i, count) { i := add(i, 1) } {
                sstore(7, add(sload(7), delta))
            }
            mstore(0, sload(7))
            return(0, 32)
        }
    }
}
