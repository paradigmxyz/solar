//@ codegen-matrix: standard
//@ run-call: stateVariable() => 79228162514264337593543950335
//@ run-call: boolVariable() => 0x100
//@ run-call: arrayElement() => 79228162514264337593543950335
//@ run-call: arrayPush() => 79228162514264337593543950335
//@ run-call: arrayPop() => 79228162514264337593543950335
//@ run-call: mappingValue() => 79228162514264337593543950335
//@ run-call: structField() => 79228162514264337593543950335
//@ run-call: structFromMemory() => 79228162514264337593543950335
//@ run-call: singleElement() => 452312848583266388373324160190187140051835877600158453279131187530910662655
//@ run-call: deleteValue() => 79228162514264337593543950335
//@ run-call: compoundAssign() => 0xff
//@ run-call: sharedSlot() => 7

// A write to a value alone in its slot updates only the value's bytes, like solc, and keeps the
// bits that assembly, a proxy or an older layout left above it.
contract C {
    address owner;
    address[] addrs;
    mapping(uint256 => address) owners;
    struct S {
        address a;
        uint256 b;
    }
    S s;
    uint8[1] single;
    address first;
    uint8 second;
    uint256 gap0;
    bool flag;
    uint256 gap1;
    uint8 counter;

    function stateVariable() external returns (uint256 r) {
        assembly {
            sstore(owner.slot, not(0))
        }
        owner = address(1);
        assembly {
            r := shr(160, sload(owner.slot))
        }
    }

    function boolVariable() external returns (uint256 r) {
        assembly {
            sstore(flag.slot, 0x100)
        }
        flag = false;
        assembly {
            r := sload(flag.slot)
        }
    }

    function arrayElement() external returns (uint256 r) {
        addrs.push(address(1));
        assembly {
            mstore(0, addrs.slot)
            sstore(keccak256(0, 32), not(0))
        }
        addrs[0] = address(2);
        assembly {
            mstore(0, addrs.slot)
            r := shr(160, sload(keccak256(0, 32)))
        }
    }

    function arrayPush() external returns (uint256 r) {
        addrs.push(address(1));
        addrs.pop();
        assembly {
            mstore(0, addrs.slot)
            sstore(keccak256(0, 32), not(0))
        }
        addrs.push(address(2));
        assembly {
            mstore(0, addrs.slot)
            r := shr(160, sload(keccak256(0, 32)))
        }
    }

    function arrayPop() external returns (uint256 r) {
        addrs.push(address(1));
        assembly {
            mstore(0, addrs.slot)
            sstore(keccak256(0, 32), not(0))
        }
        addrs.pop();
        assembly {
            mstore(0, addrs.slot)
            r := shr(160, sload(keccak256(0, 32)))
        }
    }

    function mappingValue() external returns (uint256 r) {
        owners[3] = address(1);
        bytes32 slot;
        assembly {
            mstore(0, 3)
            mstore(32, owners.slot)
            slot := keccak256(0, 64)
            sstore(slot, not(0))
        }
        owners[3] = address(2);
        assembly {
            r := shr(160, sload(slot))
        }
    }

    function structField() external returns (uint256 r) {
        assembly {
            sstore(s.slot, not(0))
        }
        s.a = address(1);
        assembly {
            r := shr(160, sload(s.slot))
        }
    }

    function structFromMemory() external returns (uint256 r) {
        assembly {
            sstore(s.slot, not(0))
        }
        s = S(address(1), 2);
        assembly {
            r := shr(160, sload(s.slot))
        }
    }

    function singleElement() external returns (uint256 r) {
        assembly {
            sstore(single.slot, not(0))
        }
        single[0] = 1;
        assembly {
            r := shr(8, sload(single.slot))
        }
    }

    function deleteValue() external returns (uint256 r) {
        assembly {
            sstore(owner.slot, not(0))
        }
        delete owner;
        assembly {
            r := shr(160, sload(owner.slot))
        }
    }

    function compoundAssign() external returns (uint256 r) {
        assembly {
            sstore(counter.slot, 0xff01)
        }
        counter += 1;
        assembly {
            r := shr(8, sload(counter.slot))
        }
    }

    function sharedSlot() external returns (uint256) {
        second = 7;
        first = address(1);
        return second;
    }
}
