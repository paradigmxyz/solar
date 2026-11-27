pragma solidity ^0.8.20;
// Types keyed by their declaration (the compiler's names): a contract's struct, enum or
// user-defined value type that shares its name with a file-level one, or with one of another
// kind, is its own type wherever it is used, also in a base's code verified in a derived
// contract. Without the compiler's names (name mode) these names are refused.

struct Top {
    uint256 z;
}

// The base's code reads the file-level `Top`, the derived contract's its own.
contract ShadowBase {
    function one(uint256 v) internal pure returns (uint256) {
        Top memory t = Top(v);
        return t.z;
    }
}

contract ShadowDerived is ShadowBase {
    struct Top {
        uint256 y;
        uint256 w;
    }

    Top stored;

    /// @custom:ensures r == v + 1
    function ok_base_scope(uint256 v) external pure returns (uint256 r) {
        Top memory t = Top(v, 1);
        r = one(t.y) + t.w;
    }

    /// @custom:ensures r == v
    function bad_base_scope(uint256 v) external pure returns (uint256 r) {
        Top memory t = Top(v, 1);
        r = one(t.y) + t.w;
    }

    /// @custom:ensures stored.w == w && stored.y == old(stored.y)
    function ok_store(uint256 w) external {
        stored.w = w;
    }

    /// @custom:ensures stored.y == old(stored.y)
    function bad_store(uint256 y) external {
        stored = Top(y, 0);
    }
}

// A struct invariant belongs to its declaration: the contract's `Box` does not have it.
/// @custom:invariant a <= 10
struct Box {
    uint256 a;
}

contract Boxes {
    struct Box {
        uint256 a;
        uint256 b;
    }

    Box mine;

    function ok_no_invariant(uint256 v) external {
        mine.a = v;
    }
}

contract FileBoxes {
    Box theirs;

    // expect: invariant of struct
    function bad_invariant(uint256 v) external {
        theirs.a = v;
    }

    function ok_invariant(uint256 v) external {
        require(v <= 10);
        theirs.a = v;
    }
}

// Enums of one name with different members, and a struct of that name.
enum E {
    Q
}

interface IA {
    enum E {
        P,
        Q,
        R
    }
    struct Q {
        uint256 v;
    }
}

contract Enums {
    /// @custom:ensures r == 2
    function ok_member() external pure returns (uint256 r) {
        r = uint256(IA.E.R);
    }

    // The file-level `E.Q` is 0; this `Q` is 1.
    /// @custom:ensures r == 0
    function bad_member() external pure returns (uint256 r) {
        r = uint256(IA.E.Q);
    }

    /// @custom:ensures r == 0
    function ok_file_enum(E e) external pure returns (uint256 r) {
        r = uint256(e) + uint256(E.Q);
    }

    /// @custom:ensures r == 0
    function bad_wide(IA.E e) external pure returns (uint256 r) {
        r = uint256(e);
    }

    /// @custom:ensures r == 0
    function ok_cast(uint8 x) external pure returns (uint256 r) {
        E e = E(x);
        r = uint256(e);
    }
}

// User-defined value types of one name: `g(W)` of the derived contract is an overload of the
// base's `g(W)`, not its override.
type W is uint256;

contract UBase {
    function g(W) internal pure returns (uint256) {
        return 1;
    }

    function viaBase(uint256 v) internal pure returns (uint256) {
        return g(W.wrap(v));
    }
}

contract UDerived is UBase {
    type W is uint256;

    function g(W) internal pure returns (uint256) {
        return 2;
    }

    /// @custom:ensures r == 12
    function ok_overload(uint256 v) external pure returns (uint256 r) {
        r = viaBase(v) * 10 + g(W.wrap(v));
    }

    /// @custom:ensures r == 22
    function bad_overload(uint256 v) external pure returns (uint256 r) {
        r = viaBase(v) * 10 + g(W.wrap(v));
    }

    /// @custom:ensures r == v
    function ok_wrap(uint256 v) external pure returns (uint256 r) {
        r = W.unwrap(W.wrap(v));
    }
}
