// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// Spec functions whose bodies are straight-line code export as their return expression with
// each local (and each reassigned parameter) replaced by the term of its latest assignment.
contract C {
    uint256 total;

    function payout(uint256 a, uint256 f, uint256 b) public pure returns (uint256) {
        uint256 fee = (a * f) / 10000;
        return a - fee + b;
    }

    function steps(uint256 a, uint256 b) public pure returns (uint256) {
        uint256 x = a + 1;
        x = x * 2;
        x += b;
        a = a - 1;
        bool big = x > 10;
        return big ? x + a : payout(x, a, b);
    }

    function current(uint256 k) public view returns (uint256) {
        uint256 t = total;
        return t + k;
    }

    /// @custom:ensures payout(a, f, b) == payout(a, f, b)
    function congruent(uint256 a, uint256 f, uint256 b) external pure {}

    /// @custom:ensures r == steps(a, b)
    function viaSteps(uint256 a, uint256 b) external pure returns (uint256 r) {
        r = steps(a, b);
    }

    /// @custom:ensures total == old(current(k))
    function bump(uint256 k) external {
        total += k;
    }
}
