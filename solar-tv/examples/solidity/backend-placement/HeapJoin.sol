pragma solidity ^0.8.0;

contract HeapJoin {
    function allocate(bool flag, uint256 value) external pure returns (bytes memory out) {
        if (flag) {
            assembly {
                mstore(0x40, add(mload(0x40), 0x20))
            }
        } else {
            assembly {
                mstore(0x40, add(mload(0x40), 0x20))
                mstore(0, value)
            }
        }
        out = new bytes(32);
        assembly {
            mstore(add(out, 32), value)
        }
    }
}
