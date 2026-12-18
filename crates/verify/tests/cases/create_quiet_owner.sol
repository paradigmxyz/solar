// The initcode prefix of a creation is read in the contract that creates: a state variable of
// that contract named like a library is that variable, not the library, so its field is no
// constant of the library and the initcode is no quiet constant.
pragma solidity ^0.8.24;

library L {
    bytes constant P = hex"00";
}

contract Child {
    struct S {
        bytes P;
    }

    S L;

    constructor(bytes memory p) {
        L.P = p;
        bytes memory code = abi.encodePacked(L.P);
        assembly {
            pop(create2(0, add(code, 32), mload(code), 0))
        }
    }
}

/// @custom:invariant x == 0
contract Host {
    uint256 x;
    uint256 y;

    function setY(uint256 v) external {
        y = v;
    }

    /// @custom:ensures y == old(y)
    function bad_create_child(bytes memory p) external {
        x = 1;
        new Child(p);
        x = 0;
    }
}
