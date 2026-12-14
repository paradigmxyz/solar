// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// Built-in per-frame `__value_sent` (`mapping(address => uint256)`) and `__selector_calls`
// (`mapping(address => mapping(bytes4 => uint256))`).

struct Payload {
    bytes data;
    string label;
    uint256 amount;
}

interface IAsset {
    function transfer(address to, uint256 amount) external returns (bool);
    function approve(address spender, uint256 amount) external returns (bool);
    function balanceOf(address account) external view returns (uint256);
    function submit(Payload calldata p) external;
}

interface IPayableSink {
    function pay(uint256 tag) external payable;
}

library ValueHelper {
    function forwardTransfer(address payable to, uint256 amount) internal {
        to.transfer(amount);
    }

    /// @custom:ensures true
    function opaqueCall(address target) internal {
        (bool ok,) = target.call("");
        require(ok);
    }

    /// @custom:ensures true
    function opaqueView(IAsset token, address who) internal view returns (uint256) {
        return token.balanceOf(who);
    }
}

contract ValueSentChecks {
    /// @custom:ensures __value_sent[to] == old(__value_sent[to]) + amount
    /// @custom:ensures forall address a :: a != to ==> __value_sent[a] == old(__value_sent[a])
    function ok_transfer(address payable to, uint256 amount) external payable {
        to.transfer(amount);
    }

    /// @custom:ensures __value_sent[to] == old(__value_sent[to]) + amount
    /// @custom:ensures forall address a :: a != to ==> __value_sent[a] == old(__value_sent[a])
    function ok_call_value_checked(address payable to, uint256 amount) external payable {
        (bool ok,) = to.call{value: amount}("");
        require(ok);
    }

    /// @custom:ensures __value_sent[to] == old(__value_sent[to]) + amount
    function bad_send_unchecked(address payable to, uint256 amount) external payable {
        require(amount > 0);
        to.send(amount);
    }

    /// @custom:ensures __value_sent[to] == old(__value_sent[to])
    function bad_send_claims_zero(address payable to, uint256 amount) external payable {
        require(amount > 0);
        to.send(amount);
    }

    /// @custom:ensures __value_sent[address(sink)] == old(__value_sent[address(sink)]) + a + b
    function ok_high_level_value_sum(IPayableSink sink, uint256 a, uint256 b) external payable {
        sink.pay{value: a}(1);
        sink.pay{value: b}(2);
    }

    /// @custom:ensures ok ==> __value_sent[address(sink)] == old(__value_sent[address(sink)]) + x
    /// @custom:ensures !ok ==> __value_sent[address(sink)] == old(__value_sent[address(sink)])
    function ok_try_catch_value(IPayableSink sink, uint256 x) external payable returns (bool ok) {
        try sink.pay{value: x}(1) {
            ok = true;
        } catch {
            ok = false;
        }
    }

    /// @custom:ensures __value_sent[address(sink)] == old(__value_sent[address(sink)]) + x
    function bad_try_catch_wrong(IPayableSink sink, uint256 x) external payable {
        require(x > 0);
        try sink.pay{value: x}(1) {} catch {}
    }

    /// @custom:ensures __value_sent[to] == old(__value_sent[to]) + amount
    /// @custom:ensures forall address a :: a != to ==> __value_sent[a] == old(__value_sent[a])
    function ok_asm_call_value(address to, uint256 amount) external payable {
        assembly {
            if iszero(call(gas(), to, amount, 0, 0, 0, 0)) {
                revert(0, 0)
            }
        }
    }

    /// @custom:ensures __value_sent[to] == old(__value_sent[to]) + amount
    function ok_lib_value_sent(address payable to, uint256 amount) external payable {
        ValueHelper.forwardTransfer(to, amount);
    }

    /// @custom:ensures forall address a :: __value_sent[a] == old(__value_sent[a])
    function bad_lib_summary_value_sent(address target) external {
        ValueHelper.opaqueCall(target);
    }

    /// @custom:ensures forall address a :: __value_sent[a] == old(__value_sent[a])
    function ok_view_lib_summary_preserves_value_sent(IAsset token, address who) external view returns (uint256) {
        return ValueHelper.opaqueView(token, who);
    }
}

contract SelectorCallsChecks {
    /// @custom:ensures __selector_calls[address(t)][IAsset.transfer.selector] == old(__selector_calls[address(t)][IAsset.transfer.selector]) + 1
    /// @custom:ensures __selector_calls[address(t)][IAsset.balanceOf.selector] == old(__selector_calls[address(t)][IAsset.balanceOf.selector]) + 1
    /// @custom:ensures __selector_calls[address(t)][IAsset.approve.selector] == old(__selector_calls[address(t)][IAsset.approve.selector])
    /// @custom:ensures forall address a :: a != address(t) ==> __selector_calls[a][IAsset.transfer.selector] == old(__selector_calls[a][IAsset.transfer.selector])
    function ok_high_level_selectors(IAsset t, address to) external {
        t.transfer(to, 1);
        t.balanceOf(to);
    }

    /// @custom:ensures __selector_calls[address(t)][IAsset.approve.selector] == old(__selector_calls[address(t)][IAsset.approve.selector]) + 1
    function bad_wrong_selector(IAsset t, address to) external {
        t.transfer(to, 1);
    }

    /// @custom:ensures __selector_calls[address(t)][bytes4(keccak256("submit((bytes,string,uint256))"))] == old(__selector_calls[address(t)][bytes4(keccak256("submit((bytes,string,uint256))"))]) + 1
    function ok_struct_with_bytes_selector(IAsset t, Payload calldata p) external {
        t.submit(p);
    }

    /// @custom:ensures forall address a, bytes4 s :: __selector_calls[a][s] == old(__selector_calls[a][s])
    function ok_empty_calldata_no_selector(address payable to, uint256 x) external payable {
        to.transfer(x);
        (bool ok,) = to.call{value: x}("");
        require(ok);
    }

    /// @custom:ensures __selector_calls[target][IAsset.transfer.selector] == old(__selector_calls[target][IAsset.transfer.selector]) + 2
    /// @custom:ensures __selector_calls[target][IAsset.approve.selector] == old(__selector_calls[target][IAsset.approve.selector]) + 1
    function ok_low_level_abi_selectors(address target, address to, uint256 amount) external {
        (bool ok1,) = target.call(abi.encodeWithSelector(IAsset.transfer.selector, to, amount));
        require(ok1);
        bytes memory data = abi.encodeCall(IAsset.transfer, (to, amount));
        (bool ok2,) = target.call(data);
        require(ok2);
        (bool ok3,) = target.call(abi.encodeWithSignature("approve(address,uint256)", to, amount));
        require(ok3);
    }

    /// @custom:ensures __selector_calls[target][IAsset.transfer.selector] == old(__selector_calls[target][IAsset.transfer.selector]) + 1
    function bad_mutated_bytes_selector(address target, address to, uint256 amount) external {
        bytes memory data = abi.encodeCall(IAsset.transfer, (to, amount));
        data[0] = 0x00;
        (bool ok,) = target.call(data);
        require(ok);
    }

    /// @custom:ensures __selector_calls[target][IAsset.transfer.selector] == old(__selector_calls[target][IAsset.transfer.selector])
    function bad_unknown_calldata_claims_unchanged(address target, bytes calldata data) external {
        (bool ok,) = target.call(data);
        require(ok);
    }

    /// @custom:ensures forall address a, bytes4 s :: a != target ==> __selector_calls[a][s] == old(__selector_calls[a][s])
    function ok_unknown_calldata_preserves_other_addr(address target, bytes calldata data) external {
        (bool ok,) = target.call(data);
        require(ok);
    }

    /// @custom:ensures __selector_calls[address(t)][IAsset.transfer.selector] >= old(__selector_calls[address(t)][IAsset.transfer.selector]) + 1
    function ok_unknown_calldata_monotone(IAsset t, address to, bytes calldata data) external {
        t.transfer(to, 1);
        (bool ok,) = address(t).call(data);
        require(ok);
    }

    /// @custom:ensures __selector_calls[target][IAsset.transfer.selector] == old(__selector_calls[target][IAsset.transfer.selector]) + 1
    /// @custom:ensures __selector_calls[target][IAsset.approve.selector] == old(__selector_calls[target][IAsset.approve.selector])
    function ok_asm_tracked_selector(address target, address to, uint256 amount) external {
        assembly {
            mstore(0x00, 0xa9059cbb)
            mstore(0x20, to)
            mstore(0x40, amount)
            if iszero(call(gas(), target, 0, 0x1c, 0x44, 0x00, 0x20)) {
                revert(0, 0)
            }
        }
    }

    /// @custom:ensures forall address a, bytes4 s :: __selector_calls[a][s] == old(__selector_calls[a][s])
    function ok_asm_empty_calldata_no_selector(address target, uint256 amount) external payable {
        assembly {
            if iszero(call(gas(), target, amount, 0, 0, 0, 0)) {
                revert(0, 0)
            }
        }
    }

    /// @custom:ensures __selector_calls[target][IAsset.transfer.selector] == old(__selector_calls[target][IAsset.transfer.selector])
    function bad_asm_untracked_selector(address target, uint256 off, uint256 len) external {
        assembly {
            pop(call(gas(), target, 0, off, len, 0, 0))
        }
    }

    /// @custom:ensures __selector_calls[address(t)][IAsset.balanceOf.selector] == old(__selector_calls[address(t)][IAsset.balanceOf.selector])
    function bad_view_lib_summary_havocs_selectors(IAsset t, address who) external view returns (uint256) {
        return ValueHelper.opaqueView(t, who);
    }
}
