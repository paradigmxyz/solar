// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Two names for one memory object are refused only once the object is written through either:
// a field or element assignment, assembly naming it, or an internal call whose callee writes
// it. Reading a value out of it, passing it to an external call (ABI-copied) or to a callee
// that only reads it, and rebinding a name write nothing. Every ok_* must verify, every bad_*
// must fail.
struct P {
    address oracle;
    uint256 lltv;
}

struct D {
    bytes data;
    uint256 n;
}

interface IOracle {
    function price() external view returns (uint256);
}

interface ICallback {
    function onBuy(P memory p, bytes memory data) external returns (bytes32);
}

interface IHealth {
    function healthy(P[] memory ps, uint256 i) external view returns (bool);
}

library M {
    function mulDivDown(uint256 x, uint256 y, uint256 d) internal pure returns (uint256) {
        return (x * y) / d;
    }
}

contract MemAliasWrites is IHealth {
    using M for uint256;

    function poke(P memory p) internal pure {
        p.lltv = 7;
    }

    function readLltv(P memory p) internal pure returns (uint256) {
        return p.lltv;
    }

    // a value argument read out of an alias, and an external call through an address read out
    // of it: neither writes the object
    function healthy(P[] memory ps, uint256 i) public view returns (bool) {
        require(i < ps.length);
        P memory p = ps[i];
        uint256 price = IOracle(p.oracle).price();
        return price.mulDivDown(p.lltv, 1e18) >= readLltv(p);
    }

    /// @custom:ensures result == ps[0].lltv
    function ok_value_args(P[] memory ps) public view returns (uint256) {
        require(ps.length > 0);
        P memory p = ps[0];
        uint256 x = uint256(1).mulDivDown(p.lltv, 1);
        healthy(ps, 0);
        return x;
    }

    function forward(P memory p) internal pure returns (uint256) {
        return readLltv(p);
    }

    // passed on to callees that only read it
    /// @custom:ensures result == ps[0].lltv
    function ok_forwarded(P[] memory ps) public pure returns (uint256 result) {
        require(ps.length > 0);
        P memory p = ps[0];
        forward(p);
        return p.lltv;
    }

    function handBack(P memory p) internal pure returns (P memory) {
        return p;
    }

    function writeHandedBack(P memory p) internal pure {
        P memory q = handBack(p);
        q.lltv = 9;
    }

    // passed on to a callee that hands the reference back, which is then written
    // expect: aliased memory is not modelled
    function bad_handed_back(P[] memory ps) public pure returns (uint256) {
        require(ps.length > 0);
        P memory p = ps[0];
        writeHandedBack(p);
        return ps[0].lltv;
    }

    // an external call ABI-copies the alias, and a rebinding writes nothing
    function ok_external_and_rebind(P memory p, bool buy, bytes memory a, bytes memory b) public {
        bytes memory d = buy ? a : b;
        d = a;
        ICallback(p.oracle).onBuy(p, d);
    }

    // expect: aliased memory is not modelled
    function bad_field_write(P[] memory ps) public pure returns (uint256) {
        require(ps.length > 0);
        P memory p = ps[0];
        p.lltv = 5;
        return ps[0].lltv;
    }

    // expect: aliased memory is not modelled
    function bad_callee_writes(P[] memory ps) public pure returns (uint256) {
        require(ps.length > 0);
        P memory p = ps[0];
        poke(p);
        return ps[0].lltv;
    }

    // expect: aliased memory is not modelled
    function bad_asm_names(P[] memory ps) public pure returns (uint256 r) {
        require(ps.length > 0);
        P memory p = ps[0];
        assembly {
            r := mload(p)
        }
    }

    // bytes stored into a struct share their memory with it
    // expect: aliased memory is not modelled
    function bad_bytes_in_struct(bytes memory b) public pure returns (uint256) {
        D memory s;
        s.data = b;
        s.data = new bytes(1);
        return b.length;
    }
}
