// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
// Each function's ghost updates, when straight-line code at the top of its body that reads only
// arguments, the environment, ghosts and literals; every other function with ghost code is listed
// with why.
/// @custom:ghost uint256 total
/// @custom:ghost mapping(address => uint256) per
/// @custom:invariant total == stored
contract G {
    uint256 stored;
    uint256 other;
    bool on;

    modifier once() {
        require(on);
        _;
    }

    modifier twice() {
        _;
        _;
    }

    /// @custom:ensures stored == old(stored) + a
    function add(uint256 a) external once {
        stored += a;
        /// @custom:ghost total = total + a
        other = 1;
        /// @custom:ghost per[msg.sender] += a
        other = 2;
    }

    /// @custom:ensures stored == old(stored)
    function none() external {
        other = 3;
    }

    /// @custom:ensures stored == old(stored) + a
    function nested(uint256 a) external {
        stored += a;
        if (a > 0) {
            /// @custom:ghost total = total + a
            other = 4;
        }
    }

    /// @custom:ensures stored == old(stored) + a
    function rerun(uint256 a) external twice {
        /// @custom:ghost total = total + a
        stored += a;
    }

    /// @custom:ensures stored == old(stored)
    function reads_storage() external {
        /// @custom:ghost total = other
        other = 5;
    }

    /// @custom:ensures stored == old(stored)
    function reads_local() external {
        uint256 l = 3;
        /// @custom:ghost total = l
        other = l;
    }

    /// @custom:ensures stored == old(stored) + a
    function reassigned(uint256 a) external {
        a = a + 1;
        /// @custom:ghost total = total + a
        stored += a - 1;
    }

    /// @custom:ensures stored == old(stored) + a
    function via_call(uint256 a) external {
        bump(a);
    }

    function bump(uint256 a) internal {
        /// @custom:ghost total = total + a
        stored += a;
    }

    /// @custom:ensures stored == old(stored)
    function early(uint256 a) external {
        if (a == 0) return;
        /// @custom:ghost total = total + 1
        other = 6;
    }
}
