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

    modifier setTo(uint256 v) {
        _;
    }

    // A modifier argument reassigns `a` before the body runs: the update reads `a + 1`.
    /// @custom:ensures stored == old(stored) + a
    function modifier_arg(uint256 a) external setTo(a = a + 1) {
        /// @custom:ghost total = total + a
        stored += a - 1;
    }

    // Two levels down, a helper sets `total` before the update here.
    /// @custom:ensures stored == old(stored) + a
    function indirect(uint256 a) external {
        outer(a);
        /// @custom:ghost total = total + 1
        other = 7;
    }

    function outer(uint256 a) internal {
        inner(a);
    }

    function inner(uint256 a) internal {
        /// @custom:ghost total = 2
        stored += a;
    }

    // An external call may re-enter `add`, which updates ghosts.
    /// @custom:ensures stored == old(stored)
    function calls_out(address t) external {
        (bool ok, ) = t.call("");
        ok;
    }

    // A successful halt before the update.
    /// @custom:ensures stored == old(stored)
    function halts(address payable t, bool b) external {
        if (b) selfdestruct(t);
        /// @custom:ghost total = total + 1
        other = 8;
    }

    // Overloads: each is keyed by its selector.
    /// @custom:ensures stored == old(stored) + a
    function over(uint256 a) external {
        /// @custom:ghost total = total + a
        stored += a;
    }

    /// @custom:ensures stored == old(stored) + a
    function over(uint128 a) external {
        /// @custom:ghost total = total + 2 * a
        stored += a;
    }

    function dbl(uint256 a) public pure returns (uint256) {
        return 2 * a;
    }

    // A spec function call would add to the call specs' bundle: refused.
    /// @custom:ensures stored == old(stored)
    function helper_rhs(uint256 a) external {
        /// @custom:ghost total = dbl(a)
        other = 9;
    }

    // An interface call, though an unrelated library has a function of the name.
    /// @custom:ensures stored == old(stored)
    function iface_call(ITouch t) external {
        t.touch();
        /// @custom:ghost total = 1
        other = 10;
    }
}

interface ITouch {
    function touch() external;
}

library Unattached {
    function touch(uint256) internal pure {}
}
