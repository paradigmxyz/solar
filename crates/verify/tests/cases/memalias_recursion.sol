// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// Least-fixpoint `mem_param_written` over recursive and mutually recursive internal calls:
// read-only recursion keeps memory parameters read-only, while direct writes, parameter-swapped
// writes, and mutually recursive writes are still detected as writes.

contract MemAliasRecursion {
    struct Config {
        uint256 step;
        uint256 cap;
    }

    /// @custom:decreases n
    /// @custom:ensures result == n * c.step
    function _readRec(Config memory c, uint256 n) internal pure returns (uint256 result) {
        if (n == 0) return 0;
        return c.step + _readRec(c, n - 1);
    }

    /// @custom:decreases n
    /// @custom:ensures result == a.length
    function _evenRead(uint256[] memory a, uint256 n) internal pure returns (uint256 result) {
        if (n == 0) return a.length;
        return _oddRead(a, n - 1);
    }

    /// @custom:decreases n
    /// @custom:ensures result == a.length
    function _oddRead(uint256[] memory a, uint256 n) internal pure returns (uint256 result) {
        if (n == 0) return a.length;
        return _evenRead(a, n - 1);
    }

    /// @custom:decreases n
    /// @custom:ensures true
    function _writeRec(uint256[] memory a, uint256 n) internal pure {
        require(a.length > 0);
        if (n == 0) {
            a[0] = 1;
            return;
        }
        _writeRec(a, n - 1);
    }

    /// @custom:decreases n
    /// @custom:ensures true
    function _swapWrite(uint256[] memory a, uint256[] memory b, uint256 n) internal pure {
        require(a.length > 0 && b.length > 0);
        if (n == 0) {
            a[0] = 1;
            return;
        }
        _swapWrite(b, a, n - 1);
    }

    /// @custom:decreases n
    /// @custom:ensures true
    function _evenWrite(uint256[] memory a, uint256 n) internal pure {
        require(a.length > 0);
        if (n == 0) return;
        _oddWrite(a, n - 1);
    }

    /// @custom:decreases n
    /// @custom:ensures true
    function _oddWrite(uint256[] memory a, uint256 n) internal pure {
        require(a.length > 0);
        if (n == 0) {
            a[0] = 1;
            return;
        }
        _evenWrite(a, n - 1);
    }

    /// @custom:requires c1.step <= 10 && c2.step <= 10 && n <= 10
    /// @custom:ensures result == n * (pick ? c1.step : c2.step)
    function ok_readonly_recursive_non_lval(
        Config memory c1,
        Config memory c2,
        bool pick,
        uint256 n
    ) external pure returns (uint256 result) {
        return _readRec(pick ? c1 : c2, n);
    }

    /// @custom:requires n <= 10
    /// @custom:ensures result == (pick ? a.length : b.length)
    function ok_readonly_mutual_recursion(
        uint256[] memory a,
        uint256[] memory b,
        bool pick,
        uint256 n
    ) external pure returns (uint256 result) {
        return _evenRead(pick ? a : b, n);
    }

    // expect: may alias a caller object the callee writes
    function bad_recursive_writes_direct(
        uint256[] memory a,
        uint256[] memory b,
        bool pick,
        uint256 n
    ) external pure {
        require(a.length > 0 && b.length > 0);
        _writeRec(pick ? a : b, n);
    }

    // expect: may alias a caller object the callee writes
    function bad_recursive_writes_swapped(
        uint256[] memory a,
        uint256[] memory b,
        uint256[] memory c,
        bool pick,
        uint256 n
    ) external pure {
        require(a.length > 0 && b.length > 0 && c.length > 0);
        _swapWrite(a, pick ? b : c, n);
    }

    // expect: may alias a caller object the callee writes
    function bad_mutual_recursion_writes(
        uint256[] memory a,
        uint256[] memory b,
        bool pick,
        uint256 n
    ) external pure {
        require(a.length > 0 && b.length > 0);
        _evenWrite(pick ? a : b, n);
    }
}
