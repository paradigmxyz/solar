contract A {
    uint256 x;
    function f(uint256 a, uint256 b) public {
        x = a;
        x = b;
        x = a + b;
    }
    function g(uint256 a) internal pure returns (uint256) { return a; }
}
