contract A {
    uint256 x;
    function f(uint256 a, uint256 b) public {
        x = a;
        /// @custom:assert (a + b == x)
        x = b;
        /// @custom:assert true
        x = a + b;
    }
    /// @custom:opaque
    function g(uint256 a) internal pure returns (uint256) { return a; }
}
