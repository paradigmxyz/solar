// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Inference under quantified contract invariants: Houdini's side queries run without
// model-based quantifier instantiation, so a false candidate is dropped as soon as E-matching
// saturates, and the loop's invariants are still found (none is written here).
/// @custom:invariant forall address a :: balance[a] <= total
/// @custom:invariant forall address a :: locked[a] ==> balance[a] == 0
contract HoudiniQuantified {
    mapping(address => uint256) balance;
    mapping(address => bool) locked;
    uint256 total;
    uint256 epoch;
    uint256 counter;

    /// @custom:ensures counter == old(counter) + n
    function ok_count(uint256 n) public {
        require(n < 1000 && counter < 2 ** 200);
        for (uint256 i = 0; i < n; i++) {
            counter += 1;
        }
    }

    /// @custom:ensures epoch == old(epoch)
    function ok_frame(uint256 n) public {
        uint256 s = 0;
        for (uint256 i = 0; i < n; i++) {
            s = i;
        }
        counter = s;
    }

    /// @custom:ensures counter == old(counter) + n + 1
    function bad_count(uint256 n) public {
        require(n < 1000 && counter < 2 ** 200);
        for (uint256 i = 0; i < n; i++) {
            counter += 1;
        }
    }
}
