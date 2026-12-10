// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Spec-side external calls must not inject runtime assumptions such as `target != address(0)` or
// unexecuted interface postconditions into the verification guard, nor leak facts across separate
// postconditions or assertions.

interface ICheck {
    function allow() external view returns (bool);
}

interface IGuarded {
    /// @custom:ensures result == 1
    function one() external view returns (uint256);
}

contract SpecCallIsolation {
    address a;
    uint256 x;

    // expect: postcondition not satisfied
    /// @custom:ensures old(ICheck(a).allow()) || true
    /// @custom:ensures false
    function bad_proves_false() external {
        require(a == address(0));
        x = 1;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures old(ICheck(a).allow())
    function bad_vacuous_call_claim() external {
        require(a == address(0));
        x = 1;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures old(ICheck(a).allow()) || true
    /// @custom:ensures old(a) != address(0)
    function bad_leaks_nonzero_after() external {}

    // expect: postcondition not satisfied
    /// @custom:ensures ICheck(t).allow() || true
    /// @custom:ensures t != address(0)
    function bad_param_target_leaks(address t) external view {}

    // expect: postcondition not satisfied
    /// @custom:ensures ICheck(a).allow() || true
    /// @custom:ensures a != address(0)
    function bad_post_state_call_leaks() external view {}

    // expect: assertion failed
    function bad_assert_call_leaks(address t) external view {
        /// @custom:assert ICheck(t).allow() || true
        /// @custom:assert t != address(0)
        uint256 y = 1;
        y;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures old(ICheck(a).allow())
    /// @custom:ensures old(a) != address(0)
    function bad_skip_gate_zero_target() external {
        if (a == address(0)) return;
        require(ICheck(a).allow());
        x = 1;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures IGuarded(t).one() == 1
    function bad_iface_ensures_uncalled(address t) external view {}

    /// @custom:ensures old(ICheck(a).allow())
    /// @custom:ensures old(a) != address(0)
    function ok_called_gate() external {
        require(ICheck(a).allow());
        x = 1;
    }

    /// @custom:ensures IGuarded(t).one() == 1
    function ok_called_iface_ensures(address t) external view returns (uint256) {
        return IGuarded(t).one();
    }
}
