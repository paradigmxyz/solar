//@ codegen-matrix: standard opt
//@[opt] compile-flags: -Ogas -Zdump=mir
//@[opt] filecheck: --check-prefix=OPT
//@ run-call: mint 0x00000000000000000000000000000000000000aa, 1 => 1, 1
//@ run-call-fail: mint 0x0000000000000000000000000000000000000000, 1 => 0x
//@ run-call: forward 0x00000000000000000000000000000000000000aa, 5 => 6
//@ run-call-fail: forward 0x0000000000000000000000000000000000000000, 5 => 0x
//@ run-call: direct 0x0000000000000000000000000000000000000000, 5 => 0
//@ run-call: direct 0x00000000000000000000000000000000000000aa, 5 => 5
//@ run-call-fail: reject 0x00000000000000000000000000000000000000aa => 0x830c4ac200000000000000000000000000000000000000000000000000000000000000aa
//@ run-call-fail: reject 0x0000000000000000000000000000000000000000 => 0x
//@ run-call-fail: rejectChecked 0x00000000000000000000000000000000000000aa => 0x830c4ac200000000000000000000000000000000000000000000000000000000000000aa
//@ run-call-fail: rejectAny 0x0000000000000000000000000000000000000000 => 0xf4560403
//@ run-call-fail: rejectAny 0x00000000000000000000000000000000000000aa => 0x830c4ac200000000000000000000000000000000000000000000000000000000000000aa
//@ run-call: join 0x000000000000000000000000000000000000000a, true => 10
//@ run-call: join 0x000000000000000000000000000000000000000a, false => 100
//@ run-call-fail: join 0x0000000000000000000000000000000000000000, true => 0x
//@ run-call-fail: drain 5 => 0x4e487b710000000000000000000000000000000000000000000000000000000000000012

// Every caller of `_update` checks `to` against zero first, so its `to == address(0)` arm
// goes. One caller of `_credit` does not, so its test stays. `_relay` passes on an argument
// that its callers checked, and `_store` gets that fact one call further down. `_fail` is
// reached only by checked calls and `_failAny` also by an unchecked one. `_join` divides by a phi
// of its argument, and `_drain` decrements its argument to zero.
contract C {
    error Zero();
    error Bad(address who);

    mapping(address => uint256) internal balances;
    mapping(uint256 => address) internal owners;
    uint256 internal total;

    function mint(address to, uint256 id) external returns (uint256, uint256) {
        require(to != address(0));
        require(owners[id] == address(0));
        _update(address(0), to, id);
        return (balances[to], total);
    }

    function transfer(address to, uint256 id) external {
        require(to != address(0));
        address from = owners[id];
        require(from == msg.sender);
        _update(from, to, id);
    }

    // OPT-LABEL: fn @_update(
    // OPT: eq arg0, 0
    // OPT-NOT: eq arg1, 0
    // OPT: ret
    function _update(address from, address to, uint256 id) internal {
        if (from == address(0)) {
            total += 1;
        } else {
            balances[from] -= 1;
        }
        if (to == address(0)) {
            total -= 1;
        } else {
            balances[to] += 1;
        }
        owners[id] = to;
    }

    function forward(address to, uint256 amount) external returns (uint256) {
        require(to != address(0));
        _relay(to, amount);
        _relay(to, amount + 1);
        return _credit(to, 0);
    }

    function direct(address to, uint256 amount) external returns (uint256) {
        return _credit(to, amount);
    }

    /// @custom:solar-inline never
    function _relay(address to, uint256 amount) internal {
        _store(to, amount);
        _store(to, amount);
    }

    // OPT-LABEL: fn @_store(
    // OPT-NOT: eq arg0, 0
    // OPT: ret
    /// @custom:solar-inline never
    function _store(address to, uint256 amount) internal {
        if (to == address(0)) {
            total = amount;
        } else {
            balances[to] = amount;
        }
    }

    // OPT-LABEL: fn @_credit(
    // OPT: eq arg0, 0
    // OPT: ret
    function _credit(address to, uint256 amount) internal returns (uint256) {
        if (to == address(0)) {
            return 0;
        }
        balances[to] += amount;
        return balances[to];
    }

    function reject(address to) external {
        require(to != address(0));
        total = 1;
        _fail(to);
    }

    function rejectOther(address to) external {
        require(to != address(0));
        total = 2;
        _fail(to);
    }

    function rejectAny(address to) external {
        total = 3;
        _failAny(to);
    }

    function rejectChecked(address to) external {
        require(to != address(0));
        total = 4;
        _failAny(to);
    }

    function join(address to, bool flag) external pure returns (uint256) {
        require(to != address(0));
        return _join(uint256(uint160(to)), flag);
    }

    // OPT-LABEL: fn @_join(
    // OPT-NOT: 0x4e487b71
    // OPT: ret
    /// @custom:solar-inline never
    function _join(uint256 x, bool flag) internal pure returns (uint256) {
        uint256 y = flag ? x : 1;
        return 100 / y;
    }

    function drain(uint256 x) external pure returns (uint256) {
        require(x != 0);
        return _drain(x);
    }

    /// @custom:solar-inline never
    function _drain(uint256 x) internal pure returns (uint256) {
        while (x != 0) {
            unchecked {
                x -= 1;
            }
        }
        return 100 / x;
    }

    // OPT-LABEL: fn @_fail(
    // OPT-NOT: eq arg0, 0
    // OPT: revert
    /// @custom:solar-inline never
    function _fail(address to) internal pure {
        if (to == address(0)) revert Zero();
        revert Bad(to);
    }

    // OPT-LABEL: fn @_failAny(
    // OPT: eq arg0, 0
    // OPT: revert
    /// @custom:solar-inline never
    function _failAny(address to) internal pure {
        if (to == address(0)) revert Zero();
        revert Bad(to);
    }
}
