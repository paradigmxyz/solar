library L {
    struct S {
        uint a;
        uint b;
    }

    enum E {
        X,
        Y
    }

    /// @notice sums
    function sum(S memory s) public pure returns (uint) {
        return s.a + s.b;
    }

    /// @notice the first of two
    function first(S[2] memory s, E e) public pure returns (uint) {
        return e == E.X ? s[0].a : s[1].a;
    }

    /// @notice counts
    function count(S[] memory s) external pure returns (uint) {
        return s.length;
    }
}

contract K {
    struct T {
        uint a;
        bool b;
    }

    /// @notice takes a struct
    function g(T memory t) external pure returns (uint) {
        return t.b ? t.a : 0;
    }
}
