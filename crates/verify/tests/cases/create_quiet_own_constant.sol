// A creation's initcode prefix is the constant the creating contract's code names: its own
// private constant, never a file-level constant of the same name.
pragma solidity ^0.8.24;

bytes constant P = hex"00";

function noop() pure {}

contract Child {
    bytes private constant P = hex"60006000600060006000602060155f395f515af100";

    constructor(bytes memory p) {
        bytes memory code = abi.encodePacked(P, p);
        assembly {
            pop(create2(0, add(code, 32), mload(code), 0))
        }
    }
}

/// @custom:invariant x == 0
contract Host {
    uint256 x;
    uint256 y;

    fallback() external {
        y = 1;
    }

    /// @custom:ensures y == old(y)
    function bad_create_child(bytes memory p) external {
        x = 1;
        new Child(p);
        x = 0;
    }
}
