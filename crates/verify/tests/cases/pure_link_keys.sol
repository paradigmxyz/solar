// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A pure call links to the spec function of its own declaration: overloads that lower to the
// same types, an override and the function it overrides each keep their own, an overload of
// the called name that is not called does not vouch for the one that is, and a member call
// links only through the function it resolves to.
type W is uint256;

interface IKeys {
    function f() external pure returns (uint256);
    function set() external;
}

library Erased {
    function f(uint256) internal pure returns (uint256) {
        uint256 r = 1;
        return r;
    }

    function f(W) internal pure returns (uint256) {
        uint256 r = 2;
        return r;
    }
}

library Overloads {
    function f(uint256 x) internal pure returns (uint256) {
        return x;
    }

    // reads scratch memory: no function of its arguments.
    function f(int256) internal pure returns (uint256 r) {
        assembly {
            r := mload(0x00)
        }
    }

    function wrap(int256 x) internal pure returns (uint256) {
        uint256 r = f(x);
        return r;
    }
}

library Unrelated {
    function f(uint256 x) internal pure returns (uint256) {
        return x;
    }
}

contract KeysBase {
    function g(uint256) internal pure virtual returns (uint256) {
        uint256 r = 1;
        return r;
    }
}

contract PureLinkKeys is KeysBase {
    function g(uint256) internal pure override returns (uint256) {
        uint256 r = 2;
        return r;
    }

    // an external call, whatever library function shares its name.
    function wrapExternal(IKeys i) internal pure returns (uint256) {
        uint256 r = i.f();
        return r;
    }

    /// @custom:ensures result == g(x)
    function ok_override_link(uint256 x) public pure returns (uint256 result) {
        return g(x);
    }

    /// @custom:ensures result
    function bad_erased_overloads() public pure returns (bool result) {
        uint256 a = Erased.f(uint256(0));
        uint256 b = Erased.f(W.wrap(0));
        return a == b;
    }

    /// @custom:ensures result
    function bad_overload_not_deterministic() public pure returns (bool result) {
        assembly {
            mstore(0x00, 1)
        }
        uint256 a = Overloads.wrap(int256(0));
        assembly {
            mstore(0x00, 2)
        }
        return a == Overloads.wrap(int256(0));
    }

    /// @custom:ensures result
    function bad_external_member(IKeys i) public returns (bool result) {
        uint256 a = wrapExternal(i);
        i.set();
        return a == wrapExternal(i);
    }

    /// @custom:ensures result
    function bad_super_override() public pure returns (bool result) {
        uint256 a = super.g(0);
        uint256 b = g(0);
        return a == b;
    }

    /// @custom:ensures result
    function bad_base_override() public pure returns (bool result) {
        uint256 a = KeysBase.g(0);
        uint256 b = g(0);
        return a == b;
    }
}
