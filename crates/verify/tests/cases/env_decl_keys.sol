pragma solidity ^0.8.20;
// Locals are keyed by their declaration: a local named like a state variable, a callee's or a
// modifier's local named like the caller's, and loops (and assembly) that write such locals.
contract EnvKeys {
    uint256 public x;
    uint256 public total;

    /// @custom:requires n <= 10
    /// @custom:ensures total == old(total)
    function ok_loop_writes_local_like_state(uint256 n) external {
        uint256 total = 0;
        /// @custom:invariant i <= n
        for (uint256 i = 0; i < n; i++) {
            total += i;
        }
    }

    /// @custom:requires n <= 10
    /// @custom:ensures total == old(total) + 1
    function bad_loop_writes_local_like_state(uint256 n) external {
        uint256 total = 0;
        /// @custom:invariant i <= n
        for (uint256 i = 0; i < n; i++) {
            total += i;
        }
    }

    /// @custom:ensures result == 0
    function bad_loop_local_havocked(uint256 n) external pure returns (uint256 result) {
        require(n == 3);
        uint256 x = 0;
        for (uint256 i = 0; i < n; i++) {
            x += 1;
        }
        result = x;
    }

    function _bump() internal {
        x += 1;
    }

    /// @custom:ensures x == old(x)
    function bad_loop_state_through_call(uint256 n) external {
        require(n == 2);
        uint256 x = 5;
        for (uint256 i = 0; i < n; i++) {
            _bump();
            x += 1;
        }
    }

    /// @custom:ensures result == 1
    function bad_asm_loop_local(uint256 n) external pure returns (uint256 result) {
        require(n == 2);
        uint256 x = 1;
        for (uint256 i = 0; i < n; i++) {
            assembly {
                x := add(x, 1)
            }
        }
        result = x;
    }

    /// @custom:requires n <= 3
    /// @custom:ensures x == old(x)
    function ok_asm_loop_local_like_state(uint256 n) external pure {
        uint256 x = 1;
        /// @custom:invariant i <= n
        for (uint256 i = 0; i < n; i++) {
            assembly {
                x := add(x, 1)
            }
        }
    }

    function _step(uint256 v) internal pure returns (uint256 w) {
        uint256 s = v;
        s += 1;
        w = s;
    }

    /// @custom:requires n <= 5
    /// @custom:ensures result == n
    function ok_loop_callee_same_local(uint256 n) external pure returns (uint256 result) {
        uint256 s = 0;
        /// @custom:invariant i <= n && s == i
        for (uint256 i = 0; i < n; i++) {
            s = _step(s);
        }
        result = s;
    }

    /// @custom:requires n <= 5
    /// @custom:ensures result == 0
    function bad_loop_callee_same_local(uint256 n) external pure returns (uint256 result) {
        uint256 s = 0;
        /// @custom:invariant i <= n && s == i
        for (uint256 i = 0; i < n; i++) {
            s = _step(s);
        }
        result = s;
    }

    function _inc(uint256 v) internal pure returns (uint256 r) {
        uint256 t = v + 1;
        r = t;
    }

    /// @custom:requires a < 100
    /// @custom:ensures result == a + 3
    function ok_callee_same_local(uint256 a) external pure returns (uint256 result) {
        uint256 t = a + 1;
        uint256 u = _inc(t);
        result = u + t - a;
    }

    /// @custom:requires a < 100
    /// @custom:ensures result == a + 4
    function bad_callee_same_local(uint256 a) external pure returns (uint256 result) {
        uint256 t = a + 1;
        uint256 u = _inc(t);
        result = u + t - a;
    }

    modifier keep() {
        uint256 r = 5;
        _;
        total = r;
    }

    /// @custom:ensures total == 5 && result == 9
    function ok_modifier_same_local() external keep returns (uint256 result) {
        uint256 r = 9;
        result = r;
    }

    /// @custom:ensures total == 9
    function bad_modifier_same_local() external keep returns (uint256 result) {
        uint256 r = 9;
        result = r;
    }

    modifier add(uint256 v) {
        _;
        total += v;
    }

    /// @custom:requires total < 100
    /// @custom:ensures total == old(total) + 1 && result == v
    function ok_modifier_param_same_name(uint256 v) external add(1) returns (uint256 result) {
        result = v;
    }

    /// @custom:requires total < 100
    /// @custom:ensures total == old(total) + v
    function bad_modifier_param_same_name(uint256 v) external add(1) returns (uint256 result) {
        require(v != 1);
        result = v;
    }

    /// @custom:ensures result == 3 && x == old(x)
    function ok_inner_scopes() external returns (uint256 result) {
        uint256 a = 1;
        {
            uint256 x = 2;
            result = a + x;
        }
        {
            uint256 x = 0;
            result += x;
            x = 7;
        }
    }

    /// @custom:ensures x == 7
    function bad_inner_scopes() external returns (uint256 result) {
        {
            uint256 x = 0;
            x = 7;
            result = x;
        }
    }
}
