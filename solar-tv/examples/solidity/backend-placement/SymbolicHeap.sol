pragma solidity ^0.8.0;

contract SymbolicHeap {
    function allocate(uint256 extra, uint256 length) external pure returns (bytes memory out) {
        require(extra <= 128 && extra % 32 == 0);
        assembly {
            mstore(0x40, add(mload(0x40), extra))
        }
        out = new bytes(length);
    }
}
