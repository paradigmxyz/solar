contract A {
    uint x;

    /// @notice from A
    /// @dev dev of A
    /// @custom:ensures x == 1
    /// @return r the result of A
    function f() external virtual returns (uint r) {
        return x;
    }

    /// @notice g of A
    /// @param k the key
    /// @custom:succeeds-if k > 0
    function g(uint k) external virtual {
        x = k;
    }
}

contract B is A {
    /// @inheritdoc A
    function f() external virtual override returns (uint) {
        return 2;
    }

    function g(uint k) external virtual override {
        x = k + 1;
    }
}

contract C is B {
    /// @inheritdoc B
    /// @dev dev of C
    function f() external override returns (uint s) {
        return 3;
    }

    /// @inheritdoc A
    function g(uint k) external override {
        x = k + 2;
    }
}

interface I {
    /// @notice the value
    /// @custom:ensures v == 0
    function v() external view returns (uint);
}

contract G is I {
    /// @inheritdoc I
    /// @custom:requires true
    uint public override v;
}
