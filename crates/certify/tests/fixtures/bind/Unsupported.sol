// A library address is a placeholder the linker fills, so exporting fails closed.

library L {
    function f(uint256 a) external pure returns (uint256) {
        return a + 1;
    }
}

contract LeanStagesLibrary {
    function g(uint256 a) external pure returns (uint256) {
        return L.f(a);
    }
}

