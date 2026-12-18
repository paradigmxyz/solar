contract Dec {
    /// @custom:decreases-extra n
    function f(uint n) public pure returns (uint) {
        return n == 0 ? 0 : f(n - 1);
    }

    /// @custom:decreases n
    function g(uint n) public pure returns (uint) {
        return n == 0 ? 0 : g(n - 1);
    }

    /// @custom:decreases-extra n
    /// @custom:decreases n + 1
    function h(uint n) public pure returns (uint) {
        return n == 0 ? 0 : h(n - 1);
    }
}
