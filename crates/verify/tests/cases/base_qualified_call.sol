pragma solidity ^0.8.20;
// `A.f()` in a contract deriving from `A` runs the `f` that `A` defines or inherits, never an
// override of it.
contract A {
    function f() internal pure virtual returns (uint256) {
        return 1;
    }

    function g() internal pure virtual returns (uint256) {
        return 10;
    }
}

contract B is A {
    function f() internal pure virtual override returns (uint256) {
        return 2;
    }
}

contract C is B {
    function f() internal pure override returns (uint256) {
        return 3;
    }

    /// @custom:ensures result == 1
    function ok_base() external pure returns (uint256 result) {
        return A.f();
    }

    /// @custom:ensures result == 2
    function ok_middle() external pure returns (uint256 result) {
        return B.f();
    }

    /// @custom:ensures result == 3
    function ok_own() external pure returns (uint256 result) {
        return C.f();
    }

    // `B` does not define `g`: it is the one `B` inherits from `A`.
    /// @custom:ensures result == 10
    function ok_inherited() external pure returns (uint256 result) {
        return B.g();
    }

    // What the virtual call `f()` returns, not `A.f()`.
    /// @custom:ensures result == 3
    function bad_base_is_static() external pure returns (uint256 result) {
        return A.f();
    }
}
// A loop that calls the base's function writes what that function writes.
contract Counted {
    uint256 public n;

    function bump() internal virtual {
        n += 1;
    }
}

contract Uncounted is Counted {
    function bump() internal pure override {}

    /// @custom:ensures n == old(n) + 3
    function ok_loop() external {
        require(n < 100);
        /// @custom:invariant i <= 3 && n == old(n) + i
        for (uint256 i = 0; i < 3; i++) {
            Counted.bump();
        }
    }

    /// @custom:ensures n == old(n)
    function bad_loop_frame() external {
        require(n < 100);
        for (uint256 i = 0; i < 3; i++) {
            Counted.bump();
        }
    }
}
