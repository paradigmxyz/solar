pragma solidity ^0.8.20;
// In memory a struct's struct or array field holds a pointer to that field's own object, not its
// contents: assembly reads that word as some word, the same twice in one block, and never as the
// field's value. Value fields keep their values.
struct S { uint256[1] a; uint256 v; }
struct T { S s; uint256 w; }
contract AsmStructRefField {
    // The head word is the pointer to `a` (0xa0 when compiled), not a[0].
    // expect: postcondition not satisfied
    /// @custom:ensures r == x
    function bad_head(uint256 x) public pure returns (uint256 r) {
        S memory s;
        s.a[0] = x;
        assembly {
            r := mload(s)
        }
    }

    /// @custom:ensures r == y
    function ok_value_field(uint256 x, uint256 y) public pure returns (uint256 r) {
        S memory s;
        s.a[0] = x;
        s.v = y;
        assembly {
            r := mload(add(s, 0x20))
        }
    }

    /// @custom:ensures r == q
    function ok_head_stable(uint256 x) public pure returns (uint256 r, uint256 q) {
        S memory s;
        s.a[0] = x;
        assembly {
            r := mload(s)
            q := mload(s)
        }
    }

    /// @custom:ensures r == x
    function ok_field_kept(uint256 x) public pure returns (uint256 r) {
        S memory s;
        s.a[0] = x;
        uint256 p;
        assembly {
            p := mload(s)
        }
        r = s.a[0];
    }

    /// @custom:ensures r == w
    function ok_nested_value(uint256 w) public pure returns (uint256 r) {
        T memory t;
        t.w = w;
        assembly {
            r := mload(add(t, 0x20))
        }
    }

    // The nested struct's head word is a pointer too, not its first field.
    // expect: postcondition not satisfied
    /// @custom:ensures r == y
    function bad_nested_head(uint256 y) public pure returns (uint256 r) {
        T memory t;
        t.s.v = y;
        assembly {
            r := mload(t)
        }
    }

    // expect: assembly writes into a Solidity memory variable
    function bad_write_head(uint256 x) public pure returns (uint256 r) {
        S memory s;
        assembly {
            mstore(s, x)
        }
        r = s.a[0];
    }
}
