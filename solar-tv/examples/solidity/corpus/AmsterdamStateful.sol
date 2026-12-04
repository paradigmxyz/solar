pragma solidity ^0.8.0;

contract AmsterdamStateful {
    fallback() external {
        assembly {
            let target := calldataload(0)
            let key := calldataload(32)
            let mode := calldataload(96)

            mstore(0, key)
            mstore(32, calldataload(64))
            mstore(64, 0)
            if iszero(call(450000, target, 0, 0, 96, 0, 0)) { revert(0, 0) }
            mstore(32, 0)
            mstore(64, eq(mode, 1))
            let cleared := call(450000, target, 0, 0, 96, 0, 0)

            for { let n := and(calldataload(128), 3) } n { n := sub(n, 1) } {
                sstore(0, add(sload(0), 1))
            }
            mstore(0, sload(0))
            mstore(32, cleared)
            mstore(64, 0)
            let to := and(calldataload(160), 63)
            let from := and(calldataload(192), 63)
            let count := and(calldataload(224), 63)
            mcopy(to, from, count)
            log1(0, 64, key)
            if eq(mode, 2) { revert(0, 64) }
            return(0, 64)
        }
    }
}

contract AmsterdamStatefulChild {
    fallback() external {
        assembly {
            let key := calldataload(0)
            let value := calldataload(32)
            sstore(key, value)
            mstore(0, value)
            log1(0, 32, key)
            if calldataload(64) { revert(0, 0) }
        }
    }
}
