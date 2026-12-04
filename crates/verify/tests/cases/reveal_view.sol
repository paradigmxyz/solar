// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// An opaque spec function may read state: revealing it, and finding how its body reaches
// itself, evaluate the body in the state where the reveal is written.
contract RevealView {
    uint256 x;

    function setX(uint256 v) public {
        x = v;
    }

    /// @custom:opaque
    function twice() internal view returns (uint256) {
        return x * 2;
    }

    /// @custom:opaque
    /// @custom:decreases n
    function sumTo(uint256 n) internal view returns (uint256) {
        return n == 0 || n > 4 ? x : x + sumTo(n - 1);
    }

    /// @custom:ensures result == twice()
    function ok_reveal_view() public view returns (uint256 result) {
        require(x < 2 ** 128);
        /// @custom:reveal twice()
        result = x * 2;
    }

    /// @custom:ensures result == sumTo(1)
    function ok_reveal_view_measured() public view returns (uint256 result) {
        require(x < 2 ** 128);
        /// @custom:reveal sumTo(1)
        /// @custom:reveal sumTo(0)
        result = x * 2;
    }

    /// @custom:ensures result == twice()
    function bad_reveal_view() public view returns (uint256 result) {
        require(x < 2 ** 128);
        /// @custom:reveal twice()
        result = x * 3;
    }
}
