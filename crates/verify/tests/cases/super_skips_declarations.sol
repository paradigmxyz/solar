// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `super.f()` runs the next base in the linearization that implements f: an interface's or an
// abstract contract's bare declaration of f in between is skipped, whichever order the bases
// are listed in.

contract Store {
    uint256 public x;
    uint256 public y;

    function put(uint256 v) public virtual {
        x = v;
    }

    function h(uint256 v) public pure virtual returns (uint256) {
        return v + 1;
    }
}

interface IPut {
    function put(uint256 v) external;
    function h(uint256 v) external pure returns (uint256);
}

abstract contract APut {
    function put(uint256 v) public virtual;
}

// linearization IfaceLast, IPut, Store: the interface sits between the override and Store
contract IfaceLast is Store, IPut {
    function put(uint256 v) public override(Store, IPut) {
        super.put(v);
    }

    /// @custom:ensures result == super.h(v)
    function h(uint256 v) public pure override(Store, IPut) returns (uint256) {
        return super.h(v);
    }

    /// @custom:ensures x == v
    /// @custom:ensures y == old(y)
    function ok_iface_last(uint256 v) external {
        put(v);
    }

    /// @custom:ensures x == old(x)
    function bad_iface_last_keeps_x(uint256 v) external {
        put(v);
    }

    /// @custom:ensures v < 100 ==> result == v + 1
    function ok_iface_last_pure(uint256 v) external pure returns (uint256) {
        require(v < 100);
        return h(v);
    }

    /// @custom:ensures result == v
    function bad_iface_last_pure(uint256 v) external pure returns (uint256) {
        require(v < 100);
        return h(v);
    }

    // super in a spec of a function that overrides nothing: relative to IfaceLast as well
    /// @custom:ensures result == super.h(v)
    function ok_spec_super(uint256 v) external pure returns (uint256) {
        return h(v);
    }

    /// @custom:ensures result == super.h(v) + 1
    function bad_spec_super(uint256 v) external pure returns (uint256) {
        return h(v);
    }
}

// linearization IfaceFirst, Store, IPut
contract IfaceFirst is IPut, Store {
    function put(uint256 v) public override(Store, IPut) {
        super.put(v);
    }

    function h(uint256 v) public pure override(Store, IPut) returns (uint256) {
        return super.h(v);
    }

    /// @custom:ensures x == v
    /// @custom:ensures y == old(y)
    function ok_iface_first(uint256 v) external {
        put(v);
    }
}

// linearization AbstractBetween, APut, Store
contract AbstractBetween is Store, APut {
    function put(uint256 v) public override(Store, APut) {
        super.put(v);
    }

    /// @custom:ensures x == v
    /// @custom:ensures y == old(y)
    function ok_abstract_between(uint256 v) external {
        put(v);
    }
}

// two overrides above the interface: each super goes one implementation further down
contract Mid is Store, IPut {
    function put(uint256 v) public virtual override(Store, IPut) {
        require(v != 0);
        super.put(v);
    }

    function h(uint256 v) public pure virtual override(Store, IPut) returns (uint256) {
        return super.h(v);
    }
}

contract Top is Mid {
    function put(uint256 v) public override {
        super.put(v * 2);
    }

    /// @custom:ensures v < 100 ==> x == v * 2
    function ok_chain(uint256 v) external {
        require(v < 100);
        put(v);
    }

    /// @custom:ensures x == v
    function bad_chain(uint256 v) external {
        require(v < 100);
        put(v);
    }

    // Mid's require is still on the path: put(0) always reverts
    /// @custom:ensures false
    function ok_chain_zero_reverts() external {
        put(0);
    }
}
