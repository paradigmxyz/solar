pragma solidity ^0.8.20;
// `A.f()` calls A's own f, not the override that a bare `f()` runs: the compiler resolves the
// callee, and the verifier runs that function.
contract A {
    uint256 internal n;

    function f() internal virtual returns (uint256) {
        n += 1;
        return 1;
    }

    function k(uint256 x) internal pure virtual returns (uint256) {
        return x;
    }
}

contract B is A {
    function f() internal override returns (uint256) {
        n += 2;
        return 2;
    }

    function k(uint256 x) internal pure override returns (uint256) {
        return x + 1;
    }

    /// @custom:ensures result == 1 && n == old(n) + 1
    function ok_base() public returns (uint256) {
        return A.f();
    }

    /// @custom:ensures result == 2 && n == old(n) + 2
    function ok_override() public returns (uint256) {
        return f();
    }

    /// @custom:ensures result == 2
    function bad_base() public returns (uint256) {
        return A.f();
    }

    /// @custom:ensures result == 7
    function ok_base_pure() public pure returns (uint256) {
        return A.k(7);
    }

    /// The loop's writes through `A.f()` are A's: the invariant holds only of them.
    /// @custom:requires m < 100 && n < 100
    /// @custom:ensures n == old(n) + m
    function ok_base_loop(uint256 m) public {
        /// @custom:invariant i <= m && n == old(n) + i
        for (uint256 i = 0; i < m; i++) {
            A.f();
        }
    }

    /// @custom:requires m < 100 && n < 100
    /// @custom:ensures n == old(n) + m
    function bad_override_loop(uint256 m) public {
        /// @custom:invariant i <= m && n == old(n) + i
        for (uint256 i = 0; i < m; i++) {
            f();
        }
    }
}
