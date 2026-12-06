contract MemoryLoop {
    fallback() external {
        assembly {
            let count := calldataload(0)
            let delta := calldataload(32)
            mstore(0, 0)
            for { let i := 0 } lt(i, count) { i := add(i, 1) } {
                mstore(0, add(mload(0), delta))
            }
            return(0, 32)
        }
    }
}
