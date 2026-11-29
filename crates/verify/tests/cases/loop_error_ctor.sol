// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A custom error constructed in a loop (require(c, E())) is no call through a function pointer:
// the loop writes only what it assigns, so state it never touches keeps its value across it.
// (The error was taken for a pointer that may hold any function, so every state variable,
// ghosts included, became unknown at the loop head.)
interface IOut {
    function out() external;
}

contract LoopErrorCtor {
    error NotSorted();
    event Seen(uint256 i);

    mapping(uint256 => uint256) kept;
    IOut target;

    function poke() external {
        target.out();
    }

    function ok_loop(uint256[] calldata xs) external returns (uint256 prev) {
        uint256 k0 = kept[7];
        for (uint256 i = 0; i < xs.length; i++) {
            require(xs[i] > prev, NotSorted());
            emit Seen(i);
            prev = xs[i];
        }
        /// @custom:assert kept[7] == k0
        prev = prev + 0;
    }

    function bad_loop(uint256[] calldata xs) external returns (uint256 k0) {
        k0 = kept[7];
        for (uint256 i = 0; i < xs.length; i++) {
            require(xs[i] > 0, NotSorted());
            kept[7] = xs[i];
        }
        /// @custom:assert kept[7] == k0
        k0 = k0 + 0;
    }
}
