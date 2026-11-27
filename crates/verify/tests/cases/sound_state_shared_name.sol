// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;

// A base's private state variable and a derived contract's of the same name are two variables
// (Base's `x` is slot 0, Derived's slot 1). Each use means the declaration the compiler
// resolves, and a spec means what its name means where it is written: Base's specs and
// invariant read Base's `x`, Derived's read Derived's, whichever contract runs them. By name
// (no compiler names) the two cannot be told apart: every function that runs in Derived is
// refused.

/// @custom:invariant x <= 100
contract Base {
    uint256 private x;

    /// @custom:requires v <= 100
    /// @custom:ensures x == v
    function setBase(uint256 v) public {
        x = v;
    }

    // Written in Base: reads Base's `x`, in Base and in Derived.
    /// @custom:requires v <= 100
    /// @custom:ensures x == v
    function ok_base_spec(uint256 v) external {
        x = v;
    }

    function baseX() internal view returns (uint256) {
        return x;
    }

    // Writes Base's `x` without the bound its invariant needs.
    function _setRaw(uint256 v) internal {
        x = v;
    }

    function baseSlot() internal view returns (uint256 s) {
        assembly {
            s := x.slot
        }
    }

    function _sstoreBase(uint256 v) internal {
        assembly {
            sstore(x.slot, v)
        }
    }
}

/// @custom:invariant x % 2 == 0
contract Derived is Base {
    uint256 public x;

    // setBase writes Base's `x`: Derived's is untouched.
    /// @custom:requires v <= 100
    /// @custom:ensures x == v
    function bad_set(uint256 v) external {
        setBase(v);
    }

    /// @custom:ensures x == 0
    function ok_keep() external {
        x = 0;
        setBase(7);
    }

    // A spec function written in Base reads Base's `x`, the spec's own `x` Derived's.
    /// @custom:ensures baseX() == 7 && x == 0
    function ok_both() external {
        x = 0;
        setBase(7);
    }

    // The loop writes Base's `x` only: Derived's is not havocked.
    /// @custom:ensures x == old(x)
    function ok_loop_base(uint256 n) external {
        for (uint256 i = 0; i < n; i++) {
            setBase(i % 100);
        }
    }

    // The loop writes Derived's `x` only: Base's is not havocked.
    function ok_loop_derived(uint256 n) external {
        uint256 b = baseX();
        for (uint256 i = 0; i < n; i++) {
            x = 2 * i;
        }
        assert(baseX() == b);
    }

    /// @custom:ensures x == old(x)
    function bad_loop_derived(uint256 n) external {
        for (uint256 i = 0; i < n; i++) {
            x = 2 * i + 2;
        }
    }

    // Each invariant is over its own `x`: Derived's may exceed Base's bound, Base's may be odd.
    function ok_inv_derived() external {
        x = 1000;
    }

    function ok_inv_base() external {
        _setRaw(99);
    }

    function bad_inv_derived() external {
        x = 3;
    }

    function bad_inv_base() external {
        _setRaw(102);
    }

    function derivedSlot() internal view returns (uint256 s) {
        assembly {
            s := x.slot
        }
    }

    // `x.slot` is each declaration's own slot.
    function ok_slots() external view {
        assert(baseSlot() != derivedSlot());
    }

    function ok_sstore(uint256 v) external {
        require(v <= 100);
        x = 4;
        _sstoreBase(v);
        assert(x == 4);
        assert(baseX() == v);
    }

    function bad_sstore(uint256 v) external {
        require(v <= 100);
        x = 4;
        _sstoreBase(v);
        assert(x == v);
    }
}

// The same without invariants (the reported case): by name, `bad_set_plain` verified and
// `ok_keep_plain` failed.
contract Plain {
    uint256 private y;

    /// @custom:ensures y == v
    function setPlain(uint256 v) public {
        y = v;
    }
}

contract PlainDerived is Plain {
    uint256 public y;

    /// @custom:ensures y == v
    function bad_set_plain(uint256 v) external {
        setPlain(v);
    }

    /// @custom:ensures y == 0
    function ok_keep_plain() external {
        y = 0;
        setPlain(7);
    }
}

// A reentrancy guard named like a derived contract's variable: the tag on the base means the
// base's own `locked`, which its modifier takes, not the derived contract's.
/// @custom:reentrancy-guard locked
contract GuardBase {
    bool private locked;

    modifier nonReentrant() {
        require(!locked);
        locked = true;
        _;
        locked = false;
    }
}

contract GuardDerived is GuardBase {
    bool public locked;

    /// @custom:ensures locked
    function ok_guarded() external nonReentrant {
        locked = true;
    }
}
