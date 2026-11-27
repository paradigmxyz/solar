pragma solidity ^0.8.20;
// A struct and an enum share the name `Item`: each use names the declaration the compiler
// resolves it to, so the base constructor that builds an `INew.Item`, and the derived one it
// runs in, are verified.
interface IOld {
    enum Item {
        A,
        B
    }
}

interface INew {
    struct Item {
        address owner;
        uint8 kind;
    }
}

contract Base {
    uint256 public h;

    constructor() {
        h = uint256(keccak256(abi.encode(INew.Item(address(1), 1))));
    }
}

contract Derived is Base {
    uint256 public total;

    /// @custom:ensures total == 1
    constructor() {
        total = 1;
    }

    /// @custom:ensures total == old(total) + v
    function ok_add(uint256 v) external {
        total += v;
    }
}
