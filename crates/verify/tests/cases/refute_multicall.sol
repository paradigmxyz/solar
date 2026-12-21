// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A multicall: a loop that delegatecalls this contract once per item, under a quantified contract
// invariant, counting the calls per target in a frame ghost. The loop havocs the count, and its
// frame condition (no key but this one changes) must hold at every key, so a wrong claim's model
// keeps moving the violation to fresh keys; the frame's strengthening gives a counterexample.
/// @custom:invariant forall address a :: bal[a] <= total
/// @custom:frame-ghost mapping(address => uint256) dcalls
contract RefuteMulticall {
    mapping(address => uint256) bal;
    uint256 total;

    function grow(uint256 v) public {
        total += v;
    }

    /// @custom:ensures forall address a :: a != address(this) ==> dcalls[a] == old(dcalls[a])
    function ok_multicall(bytes[] calldata data) public {
        uint256 i = 0;
        /// @custom:invariant i <= data.length
        /// @custom:invariant dcalls[address(this)] == old(dcalls[address(this)]) + i
        /// @custom:invariant forall address a :: a != address(this) ==> dcalls[a] == old(dcalls[a])
        while (i < data.length) {
            /// @custom:ghost dcalls[address(this)] = dcalls[address(this)] + 1
            (bool ok,) = address(this).delegatecall(data[i]);
            require(ok);
            i++;
        }
    }

    // expect: counterexample
    /// @custom:ensures data.length > 0 ==> (forall address a :: dcalls[a] == old(dcalls[a]))
    function bad_multicall_frame(bytes[] calldata data) public {
        uint256 i = 0;
        /// @custom:invariant i <= data.length
        /// @custom:invariant dcalls[address(this)] == old(dcalls[address(this)]) + i
        /// @custom:invariant forall address a :: a != address(this) ==> dcalls[a] == old(dcalls[a])
        while (i < data.length) {
            /// @custom:ghost dcalls[address(this)] = dcalls[address(this)] + 1
            (bool ok,) = address(this).delegatecall(data[i]);
            require(ok);
            i++;
        }
    }

    // expect: counterexample
    /// @custom:ensures dcalls[address(this)] == old(dcalls[address(this)]) + data.length + 1
    function bad_multicall_count(bytes[] calldata data) public {
        uint256 i = 0;
        /// @custom:invariant i <= data.length
        /// @custom:invariant dcalls[address(this)] == old(dcalls[address(this)]) + i
        /// @custom:invariant forall address a :: a != address(this) ==> dcalls[a] == old(dcalls[a])
        while (i < data.length) {
            /// @custom:ghost dcalls[address(this)] = dcalls[address(this)] + 1
            (bool ok,) = address(this).delegatecall(data[i]);
            require(ok);
            i++;
        }
    }
}
