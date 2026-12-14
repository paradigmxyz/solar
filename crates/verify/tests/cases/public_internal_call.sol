// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// Internal calls to `public` functions skip the external dispatcher: a non-payable `public`
// function's `msg.value == 0` assumption (and a payable `public` function's external ETH credit)
// must not leak into a `payable` or standalone internal caller.
contract PublicNonPayableInternal {
    uint256 public stored;

    /// @custom:ensures msg.value == 0
    /// @custom:ensures result == stored
    function ok_helper() public view returns (uint256 result) {
        return stored;
    }

    // Payable caller calling `ok_helper()` internally must NOT assume `msg.value == 0`.
    /// @custom:ensures false
    function bad_payable_calls_public() external payable returns (uint256) {
        require(msg.value > 0);
        return ok_helper();
    }

    // Payable caller still sees the real body of `ok_helper()` when inlined.
    /// @custom:ensures result == stored
    function ok_payable_reads_public() external payable returns (uint256 result) {
        return ok_helper();
    }

    // A payable caller must not prove `msg.value == 0` merely by calling a non-payable public view.
    /// @custom:ensures msg.value == 0
    function bad_payable_claims_zero_value() external payable returns (uint256) {
        return ok_helper();
    }

    // Assembly callvalue() inside a public non-payable function: `result == 0` holds externally,
    // not when called internally from a payable caller.
    /// @custom:ensures result == 0
    function ok_asm_callvalue() public view returns (uint256 result) {
        assembly {
            result := callvalue()
        }
    }

    /// @custom:ensures false
    function bad_payable_asm_callvalue() external payable returns (uint256) {
        require(msg.value > 0);
        uint256 v = ok_asm_callvalue();
        require(v > 0);
        return v;
    }

    // A trusted public non-payable function cannot be inlined, so an internal call from a payable
    // caller must prove `msg.value == 0`.
    /// @custom:trusted
    /// @custom:ensures msg.value == 0
    function trusted_public() public view returns (uint256) {
        return stored;
    }

    /// @custom:ensures result == stored
    function bad_payable_calls_trusted_public() external payable returns (uint256 result) {
        return trusted_public();
    }

    /// @custom:ensures msg.value == 0
    function ok_payable_guarded_trusted_public() external payable returns (uint256) {
        require(msg.value == 0);
        return trusted_public();
    }
}

contract PublicPayableInternal {
    /// @custom:ensures address(this).balance >= msg.value
    function ok_payable_helper() public payable returns (uint256) {
        return address(this).balance;
    }

    // After draining ETH, an internal call to `ok_payable_helper()` does NOT credit msg.value again.
    /// @custom:ensures false
    function bad_drained_payable_internal(address payable sink) external payable returns (uint256) {
        require(msg.value > 0);
        (bool ok,) = sink.call{value: address(this).balance}("");
        require(ok);
        require(address(this).balance == 0);
        return ok_payable_helper();
    }
}

// Regression: reading a struct field inside an early-return branch must not leak its range
// constraint onto the fall-through path.
contract BranchReadRange {
    struct Entry {
        uint104 base;
        uint128 scaled;
    }

    mapping(address => Entry) internal entries;

    function _step(address k, uint104 amt) internal returns (uint104, bool) {
        Entry storage e = entries[k];
        uint104 base = e.base;
        require(base != 0);
        uint104 part = uint104(e.scaled / 1e9);
        uint104 total = base + part;
        uint104 used = amt < total ? amt : total;
        if (used < part) {
            e.scaled -= uint128(used) * 1e9;
            /// @custom:assert uint256(entries[k].scaled) == old(uint256(entries[k].scaled)) - uint256(used) * 1e9
            return (used, true);
        }
        e.scaled = 0;
        e.base = total - used;
        return (used, total != used);
    }

    // Fall-through path (`used > old(entries[k].scaled) / 1e9`) remains reachable.
    /// @custom:ensures used > old(entries[k].scaled) / 1e9 ==> false
    function bad_fallthrough_unreachable(address k, uint104 amt) external returns (uint104 used, bool rem) {
        (used, rem) = _step(k, amt);
    }
}
