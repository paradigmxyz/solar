//@ codegen-matrix: standard opt
//@[opt] compile-flags: -Ogas -Zdump=mir
//@[opt] filecheck: --check-prefix=OPT
//@ run-call: mint 0x00000000000000000000000000000000000000aa, 1 => 1, 1
//@ run-call-fail: mint 0x0000000000000000000000000000000000000000, 1 => 0x
//@ run-call: forward 0x00000000000000000000000000000000000000aa, 5 => 6
//@ run-call-fail: forward 0x0000000000000000000000000000000000000000, 5 => 0x
//@ run-call: direct 0x0000000000000000000000000000000000000000, 5 => 0
//@ run-call: direct 0x00000000000000000000000000000000000000aa, 5 => 5

// Every caller of `_update` checks `to` against zero first, so its `to == address(0)` arm
// goes. One caller of `_credit` does not, so its test stays. `_relay` passes on an argument
// that its callers checked, and `_store` gets that fact one call further down.
contract C {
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
}
