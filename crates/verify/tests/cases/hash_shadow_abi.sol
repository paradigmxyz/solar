// A parameter named abi is not the global: abi.encodePacked(..) on it is a call that may return
// any bytes, so the hash of its result is no constant.
pragma solidity ^0.8.0;

interface I {
    function encodePacked(bytes memory p) external returns (bytes memory);
}

contract HashAbiShadow {
    function bad_packed_fold(I abi) external {
        bytes32 h = keccak256(abi.encodePacked(bytes("ok")));
        assert(h == keccak256(bytes("ok")));
    }
}
