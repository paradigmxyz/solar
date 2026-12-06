pragma solidity ^0.8.20;
// Assembly that points a calldata struct of value-type fields at the start of calldata bytes
// (`s := data.offset`), once the bytes are shown to hold its words, reads the struct as
// abi.decode(data, (S)) does: each field any value of its type. The words the block reads at `s`
// are any words, so its clean-word checks may revert on any path. Any other assignment to a
// calldata struct, or a struct with a field that is not a value type, is refused.
contract AsmCalldataStruct {
    struct S {
        address a;
        uint128 b;
        bool c;
        bytes32 d;
    }

    struct D {
        uint256 x;
        uint256[] ys;
    }

    function decode(bytes calldata data) internal pure returns (S calldata s) {
        if (data.length < 0x80) revert();
        assembly {
            s := data.offset
            let dirty := or(shr(160, calldataload(s)), shr(128, calldataload(add(s, 0x20))))
            dirty := or(dirty, gt(calldataload(add(s, 0x40)), 1))
            if dirty { revert(0x00, 0x00) }
        }
    }

    /// @custom:ensures data.length >= 0x80 && r == uint160(a) % 2**160 && b <= type(uint128).max
    function ok_decode(bytes calldata data) external pure returns (uint256 r, address a, uint128 b) {
        S calldata s = decode(data);
        a = s.a;
        b = s.b;
        r = uint160(s.a);
    }

    /// @custom:ensures r == b
    function ok_stable(bytes calldata data) external pure returns (uint128 r, uint128 b) {
        S calldata s = decode(data);
        r = s.b;
        b = s.b;
    }

    // The fields are any values: nothing ties them to a constant.
    // expect: postcondition not satisfied
    /// @custom:ensures r == 0
    function bad_field_value(bytes calldata data) external pure returns (uint128 r) {
        r = decode(data).b;
    }

    // The words the block checks are any words, so the check may revert.
    // expect: function may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds-if data.length >= 0x80
    function bad_succeeds(bytes calldata data) external pure returns (uint128 r) {
        r = decode(data).b;
    }

    // Without the length check the struct may reach past the end of the bytes.
    // expect: calldata struct `s` read in place may reach past the end of `data`
    function bad_no_guard(bytes calldata data) external pure returns (uint128 r) {
        S calldata s;
        assembly {
            s := data.offset
        }
        r = s.b;
    }

    // expect: calldata struct `s` read in place may reach past the end of `data`
    function bad_short_guard(bytes calldata data) external pure returns (uint128 r) {
        if (data.length < 0x60) revert();
        S calldata s;
        assembly {
            s := data.offset
        }
        r = s.b;
    }

    // expect: only `.offset` of calldata bytes is modelled
    function bad_other_source(bytes calldata data) external pure returns (uint128 r) {
        if (data.length < 0x80) revert();
        S calldata s;
        assembly {
            s := add(data.offset, 0x20)
        }
        r = s.b;
    }

    // expect: only `.offset` of calldata bytes is modelled
    function bad_reassign(bytes calldata data) external pure returns (uint128 r) {
        S calldata s = decode(data);
        assembly {
            s := add(s, 0x20)
        }
        r = s.b;
    }

    // expect: field `ys` of type uint256[] is not a value type
    function bad_dynamic_field(bytes calldata data) external pure returns (uint256 r) {
        if (data.length < 0x40) revert();
        D calldata s;
        assembly {
            s := data.offset
        }
        r = s.x;
    }

    // A calldata struct in assembly is a calldata offset, not memory holding its fields.
    // expect: postcondition not satisfied
    /// @custom:ensures r == uint160(p.a)
    function bad_param_word(S calldata p) external pure returns (uint256 r) {
        assembly {
            r := mload(p)
        }
    }

    /// @custom:ensures r == q
    function ok_param_word_stable(S calldata p) external pure returns (uint256 r, uint256 q) {
        assembly {
            r := calldataload(p)
            q := calldataload(p)
        }
    }
    /// @custom:ensures !c ==> r == b0
    function ok_branch(bytes calldata data, S calldata s, bool c) external pure returns (uint128 r, uint128 b0) {
        b0 = s.b;
        if (data.length < 0x80) revert();
        assembly {
            if c { s := data.offset }
        }
        r = s.b;
    }

    // Past a branch that may not have set it, `s` need not be `data.offset`.
    // expect: postcondition not satisfied
    /// @custom:ensures r == 1
    function bad_branch_word(bytes calldata data, S calldata s, bool c) external pure returns (uint256 r) {
        if (data.length < 0x80) revert();
        assembly {
            if c { s := data.offset }
            r := eq(s, data.offset)
        }
    }
}
