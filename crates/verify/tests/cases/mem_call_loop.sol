// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// An internal call in a loop body that writes a memory array passed to it changes the caller's
// array: the loop's head must forget what it knew of that array, or a false postcondition after
// the loop verifies. Such loops are refused until the call's writes are modelled precisely.
// Every ok_* must verify, every bad_* must fail.
library MemLoopLib {
    function poke(uint256[] memory xs) internal pure {
        xs[0] = 7;
    }
}

contract MemCallLoop {
    using MemLoopLib for uint256[];

    struct S {
        uint256[] xs;
    }

    function poke(uint256[] memory xs) internal pure {
        xs[0] = 7;
    }

    function pokeAt(uint256[] memory xs, uint256 i) internal pure {
        xs[i] = 7;
    }

    // expect: not supported in a loop yet
    /// @custom:ensures r == 0
    function bad_call_in_loop(uint256 n) external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](1);
        for (uint256 i = 0; i < n; i++) {
            poke(a);
        }
        r = a[0];
    }

    // expect: not supported in a loop yet
    /// @custom:requires xs.length > 2
    /// @custom:ensures xs[1] == 0
    function bad_indexed_call_in_loop(uint256[] memory xs) public pure {
        xs[1] = 0;
        for (uint256 i = 0; i < xs.length; i++) {
            pokeAt(xs, i);
        }
    }

    // expect: not supported in a loop yet
    /// @custom:ensures r == 0
    function bad_library_call_in_loop(uint256 n) external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](1);
        for (uint256 i = 0; i < n; i++) {
            MemLoopLib.poke(a);
        }
        r = a[0];
    }

    // expect: not supported in a loop yet
    /// @custom:ensures r == 0
    function bad_using_for_in_loop(uint256 n) external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](1);
        for (uint256 i = 0; i < n; i++) {
            a.poke();
        }
        r = a[0];
    }

    // expect: not supported in a loop yet
    /// @custom:ensures r == 0
    function bad_field_in_loop(uint256 n) external pure returns (uint256 r) {
        S memory s = S(new uint256[](1));
        for (uint256 i = 0; i < n; i++) {
            poke(s.xs);
        }
        r = s.xs[0];
    }

    function twice(uint256 x) internal pure returns (uint256) {
        return 2 * x;
    }

    /// A call that takes no memory argument leaves the array known across the loop.
    /// @custom:ensures r == 5
    function ok_scalar_call_in_loop(uint256 n) external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](1);
        a[0] = 5;
        for (uint256 i = 0; i < n && i < 10; i++) {
            twice(i);
        }
        r = a[0];
    }

    // reads the array in assembly and reverts with it: writes no memory
    function bubble(uint256[] memory xs) internal pure {
        assembly ("memory-safe") {
            revert(add(xs, 0x20), mul(mload(xs), 0x20))
        }
    }

    // writes the array in assembly
    function scribble(uint256[] memory xs) internal pure {
        assembly ("memory-safe") {
            mstore(add(xs, 0x20), 7)
        }
    }

    // aliases the array in assembly, then writes through the alias in Solidity
    function sneak(uint256[] memory xs) internal pure {
        uint256[] memory m;
        assembly ("memory-safe") {
            m := xs
        }
        m[0] = 7;
    }

    // expect: not supported in a loop yet
    /// @custom:ensures r == 5
    function bad_asm_alias_call_in_loop(uint256 n) external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](1);
        a[0] = 5;
        for (uint256 i = 0; i < n && i < 10; i++) {
            sneak(a);
        }
        r = a[0];
    }

    function check(bool ok, uint256[] memory xs) internal pure returns (uint256[] memory) {
        if (!ok) bubble(xs);
        return xs;
    }

    // passes an array of its own on to calls that alias and write it
    function step(bool ok) internal pure {
        uint256[] memory ys = new uint256[](1);
        check(ok, ys);
        poke(ys);
    }

    /// An assembly block that only reads the array leaves it known across the loop.
    /// @custom:ensures r == 5
    function ok_asm_read_call_in_loop(uint256 n) external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](1);
        a[0] = 5;
        for (uint256 i = 0; i < n && i < 10; i++) {
            bubble(a);
        }
        r = a[0];
    }

    // expect: not supported in a loop yet
    /// @custom:ensures r == 5
    function bad_asm_write_call_in_loop(uint256 n) external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](1);
        a[0] = 5;
        for (uint256 i = 0; i < n && i < 10; i++) {
            scribble(a);
        }
        r = a[0];
    }

    /// What a callee does with arrays of its own doesn't reach the loop's arrays.
    /// @custom:ensures r == 5
    function ok_callee_local_in_loop(uint256 n) external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](1);
        a[0] = 5;
        for (uint256 i = 0; i < n && i < 10; i++) {
            step(true);
        }
        r = a[0];
    }

    /// An array declared in the body is fresh each iteration: the call writing it isn't refused.
    /// @custom:ensures r == 5
    function ok_body_local_in_loop(uint256 n) external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](1);
        a[0] = 5;
        for (uint256 i = 0; i < n && i < 10; i++) {
            uint256[] memory b = new uint256[](1);
            poke(b);
        }
        r = a[0];
    }

    /// The same, with a false claim about the loop's own array: still fails.
    /// @custom:ensures r == 6
    function bad_body_local_in_loop(uint256 n) external pure returns (uint256 r) {
        uint256[] memory a = new uint256[](1);
        a[0] = 5;
        for (uint256 i = 0; i < n && i < 10; i++) {
            uint256[] memory b = new uint256[](1);
            poke(b);
        }
        r = a[0];
    }
}
