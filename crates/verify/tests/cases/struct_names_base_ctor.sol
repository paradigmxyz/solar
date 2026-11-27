pragma solidity ^0.8.20;
// A struct and an enum share the name `Item`. Without the compiler's names (name mode) a base
// constructor that reaches it runs as part of the derived one, which never mentions it: neither
// constructor is verified. With them each `Item` is its own type, and both are.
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

    /// @custom:ensures total == old(total) + v
    function bad_add(uint256 v) external {
        total += v + 1;
    }

    /// @custom:ensures r == 1 && k == 1
    function ok_item(address o) external pure returns (uint256 r, uint256 k) {
        INew.Item memory it = INew.Item(o, 1);
        r = uint256(IOld.Item.B);
        k = it.kind;
    }

    /// @custom:ensures r == 0
    function bad_item(address o) external pure returns (uint256 r) {
        INew.Item memory it = INew.Item(o, 1);
        r = uint256(IOld.Item.B) * it.kind;
    }
}

contract DerivedWrong is Base {
    uint256 public total;

    /// @custom:ensures total == 2
    constructor() {
        total = 1;
    }
}
