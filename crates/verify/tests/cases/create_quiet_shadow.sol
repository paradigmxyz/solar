// A local or parameter named `abi` is not the global: `abi.encodePacked(..)` on it is a call that
// may return any initcode, so a create from it may run outside code, which may reenter. Each
// bad_* fails or is refused.
pragma solidity ^0.8.24;

interface I {
    function encodePacked(bytes memory p, bytes memory data) external returns (bytes memory);
}

interface J {
    function encodePacked(bytes memory p, uint256 n) external returns (bytes memory);
}

/// @custom:invariant x == 0
contract C {
    uint256 x;

    function bad_create_data(I abi, bytes memory data) external returns (address a) {
        bytes memory code = abi.encodePacked(hex"00", data);
        x = 1;
        assembly {
            a := create2(0, add(code, 32), mload(code), 0)
        }
        x = 0;
    }

    function bad_create_value(J abi, uint256 n) external returns (address a) {
        bytes memory code = abi.encodePacked(hex"00", n);
        x = 1;
        assembly {
            a := create2(0, add(code, 32), mload(code), 0)
        }
        x = 0;
    }
}
