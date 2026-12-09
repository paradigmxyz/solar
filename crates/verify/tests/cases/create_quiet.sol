// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// A creation from abi.encodePacked(P, data), P a constant initcode prefix that runs straight to
// a halt (SSTORE2's: CODECOPY the data, RETURN it), runs no outside code: no invariant check
// before it and no havoc after it. A prefix that calls out is an external call.
library Store {
    bytes constant PREFIX = hex"600b380380600b5f395ff3";
    // CALL(gas, caller, 0, 0, 0, 0, 0) then STOP
    bytes constant CALLING = hex"60006000600060006000335af100";

    /// @custom:ensures true
    function store(bytes memory data) internal returns (address a) {
        bytes memory code = abi.encodePacked(PREFIX, data);
        assembly {
            a := create2(0, add(code, 0x20), mload(code), 0)
        }
    }

    /// @custom:ensures true
    function storeCalling(bytes memory data) internal returns (address a) {
        bytes memory code = abi.encodePacked(CALLING, data);
        assembly {
            a := create2(0, add(code, 0x20), mload(code), 0)
        }
    }
}

// an alias names what it names where it is declared.
library Aliased {
    bytes constant P = hex"60006000600060006000335af100";
    bytes constant Q = P;
    bytes constant R = hex"600b380380600b5f395ff3";
    bytes constant S = R;
}

/// @custom:invariant x == 0
contract QuietCreate {
    bytes constant P = hex"00";
    bytes constant R = hex"60006000600060006000335af100";
    bytes constant PREFIX = hex"600b380380600b5f395ff3";
    bytes constant CALLING = hex"60006000600060006000335af100";
    uint256 x;
    uint256 y;

    /// @custom:ensures y == old(y)
    function ok_inline(bytes memory data) external returns (address a) {
        x = 1;
        bytes memory code = abi.encodePacked(PREFIX, data);
        assembly {
            a := create2(0, add(code, 0x20), mload(code), 0)
        }
        x = 0;
    }

    // expect: contract invariant must hold before an external call
    function bad_inline_calling(bytes memory data) external returns (address a) {
        x = 1;
        bytes memory code = abi.encodePacked(CALLING, data);
        assembly {
            a := create2(0, add(code, 0x20), mload(code), 0)
        }
        x = 0;
    }

    // a summarized callee that creates quietly writes no state
    /// @custom:ensures y == old(y)
    function ok_summary(bytes memory data) external {
        Store.store(data);
    }

    /// @custom:ensures y == old(y)
    function bad_summary_calling(bytes memory data) external {
        Store.storeCalling(data);
    }

    /// @custom:ensures y == old(y)
    function ok_alias_scope(bytes memory data) external returns (address a) {
        x = 1;
        bytes memory code = abi.encodePacked(Aliased.S, data);
        assembly {
            a := create2(0, add(code, 0x20), mload(code), 0)
        }
        x = 0;
    }

    // expect: contract invariant must hold before an external call
    function bad_alias_scope(bytes memory data) external returns (address a) {
        x = 1;
        bytes memory code = abi.encodePacked(Aliased.Q, data);
        assembly {
            a := create2(0, add(code, 0x20), mload(code), 0)
        }
        x = 0;
    }
}
