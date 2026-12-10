// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Inline-assembly `delegatecall` (directly or through an internal library helper) counts against
// `__delegatecalls` and havocs all mutable storage (including raw storage, balance, and under a
// reentrancy lock) without re-assuming contract invariants or `@custom:call-stable` relations.

library DelegateLib {
    function delegateNoReturn(address target, bytes memory data) internal returns (bool success) {
        assembly ("memory-safe") {
            success := delegatecall(gas(), target, add(data, 0x20), mload(data), 0x00, 0x00)
        }
    }
}

contract YulDelegateCall {
    uint256 public x;
    bytes32 private constant SLOT = keccak256("example.delegate.slot");

    /// @custom:ensures __delegatecalls[target] == old(__delegatecalls[target]) + 1
    /// @custom:ensures forall address a :: a != target ==> __delegatecalls[a] == old(__delegatecalls[a])
    /// @custom:ensures forall address a :: __calls[a] == old(__calls[a])
    /// @custom:ensures forall address a :: __staticcalls[a] == old(__staticcalls[a])
    /// @custom:ensures forall address a :: __valuecalls[a] == old(__valuecalls[a])
    function ok_asm_delegatecall_counts(address target, bytes memory data) external returns (bool ok) {
        assembly ("memory-safe") {
            ok := delegatecall(gas(), target, add(data, 0x20), mload(data), 0x00, 0x00)
        }
    }

    /// @custom:ensures __delegatecalls[target] == old(__delegatecalls[target]) + 1
    /// @custom:ensures forall address a :: __calls[a] == old(__calls[a])
    function ok_lib_delegatecall_counts(address target, bytes memory data) external returns (bool) {
        return DelegateLib.delegateNoReturn(target, data);
    }

    // expect: postcondition not satisfied
    /// @custom:ensures x == 7
    function bad_lib_delegatecall_havocs_storage(address target, bytes memory data) external {
        x = 7;
        DelegateLib.delegateNoReturn(target, data);
    }

    // expect: postcondition not satisfied
    /// @custom:ensures __raw[uint256(SLOT)] == 42
    function bad_asm_delegatecall_havocs_raw(address target, bytes memory data) external {
        bytes32 slot = SLOT;
        assembly ("memory-safe") {
            sstore(slot, 42)
            pop(delegatecall(gas(), target, add(data, 0x20), mload(data), 0x00, 0x00))
        }
    }
}

/// @custom:invariant x == 0
/// @custom:call-stable y >= old(y)
contract DelegateBreaksContracts {
    uint256 x;
    uint256 y;

    // expect: contract invariant not preserved
    // expect: call-stable relation not kept from entry to exit
    function bad_delegatecall_not_assumed_preserving(address target, bytes memory data) external {
        DelegateLib.delegateNoReturn(target, data);
    }

    // expect: contract invariant must hold before an external call (reentrancy)
    function bad_delegatecall_checks_inv_before(address target, bytes memory data) external {
        x = 1;
        DelegateLib.delegateNoReturn(target, data);
    }
}

/// @custom:ghost bool migrated
/// @custom:invariant !migrated ==> x == 0
/// @custom:call-stable (old(migrated) ==> migrated) && (!migrated ==> y >= old(y))
contract DelegateWithBlockTailGhost {
    uint256 x;
    uint256 y;

    /// @custom:ensures migrated
    function ok_migrate_sets_ghost_before_and_after(address target, bytes memory data) external {
        /// @custom:ghost migrated = true
        DelegateLib.delegateNoReturn(target, data);
        /// @custom:ghost migrated = true
    }

    // expect: postcondition not satisfied
    /// @custom:ensures y == old(y)
    function bad_unguarded_frame_after_delegatecall(address target, bytes memory data) external {
        /// @custom:ghost migrated = true
        DelegateLib.delegateNoReturn(target, data);
        /// @custom:ghost migrated = true
    }
}

/// @custom:reentrancy-guard locked
contract LockedDelegate {
    bool locked;
    uint256 public x;

    modifier lock() {
        require(!locked);
        locked = true;
        _;
        locked = false;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures x == 9
    function bad_sol_delegatecall_bypasses_lock(address target, bytes calldata data) external lock {
        x = 9;
        (bool ok,) = target.delegatecall(data);
        require(ok);
    }

    // expect: postcondition not satisfied
    /// @custom:ensures x == 9
    function bad_asm_delegatecall_bypasses_lock(address target, bytes memory data) external lock {
        x = 9;
        require(DelegateLib.delegateNoReturn(target, data));
    }
}
