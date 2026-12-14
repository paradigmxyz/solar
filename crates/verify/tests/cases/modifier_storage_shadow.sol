// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// Storage-pointer lexical scoping across modifiers, function bodies, and nested blocks:
// a modifier and a function body can both declare a storage pointer named `$` (the ERC-7201
// convention) pointing to different structs without colliding.

contract ModifierStorageShadow {
    struct InitState {
        bool initialized;
        bool initializing;
    }

    struct AppState {
        address owner;
        uint256 value;
    }

    struct AuditState {
        uint256 count;
    }

    // Fixed ERC-7201-style slots (distinct compile-time constants).
    bytes32 private constant INIT_SLOT = 0x1111111111111111111111111111111111111111111111111111111111111100;
    bytes32 private constant APP_SLOT = 0x2222222222222222222222222222222222222222222222222222222222222200;
    bytes32 private constant AUDIT_SLOT = 0x3333333333333333333333333333333333333333333333333333333333333300;

    function _initStorage() internal pure returns (InitState storage $) {
        assembly {
            $.slot := INIT_SLOT
        }
    }

    function _appStorage() internal pure returns (AppState storage $) {
        assembly {
            $.slot := APP_SLOT
        }
    }

    function _auditStorage() internal pure returns (AuditState storage $) {
        assembly {
            $.slot := AUDIT_SLOT
        }
    }

    modifier initializer() {
        InitState storage $ = _initStorage();
        require(!$.initialized && !$.initializing);
        $.initialized = true;
        $.initializing = true;
        _;
        $.initializing = false;
    }

    modifier counted() {
        AuditState storage $;
        assembly {
            $.slot := AUDIT_SLOT
        }
        $.count += 1;
        _;
    }

    /// @custom:ensures _initStorage().initialized && !_initStorage().initializing
    /// @custom:ensures _appStorage().owner == msg.sender && _appStorage().value == x
    function ok_shadow_in_body(uint256 x) external initializer {
        AppState storage $ = _appStorage();
        $.owner = msg.sender;
        $.value = x;
    }

    /// @custom:ensures _initStorage().initialized && !_initStorage().initializing
    /// @custom:ensures _appStorage().owner == msg.sender && _appStorage().value == x
    /// @custom:ensures _auditStorage().count == old(_auditStorage().count) + 1
    function ok_shadow_chained_modifiers(uint256 x) external initializer counted {
        AppState storage $;
        assembly {
            $.slot := APP_SLOT
        }
        $.owner = msg.sender;
        $.value = x;
    }

    /// @custom:ensures _appStorage().value == x
    /// @custom:ensures _auditStorage().count == old(_auditStorage().count) + 1
    function ok_nested_block_shadow(uint256 x) external {
        AppState storage $ = _appStorage();
        {
            AuditState storage $;
            assembly {
                $.slot := AUDIT_SLOT
            }
            $.count += 1;
        }
        {
            uint256 $ = x;
            require($ == x);
        }
        $.value = x;
    }

    /// @custom:ensures _appStorage().value == x + 1
    function bad_wrong_postcondition(uint256 x) external initializer {
        AppState storage $ = _appStorage();
        $.owner = msg.sender;
        $.value = x;
    }
}
