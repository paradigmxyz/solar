// Nested library calls to summarized sibling helpers must propagate call counters and host
// invariant / reentrancy checks, and a library helper sharing a name with its caller must not
// be treated as self-recursive when inheriting succeeds-if.
interface IPing {
    function ping() external view returns (bool);
}

library Lib {
    function outer(address t) internal view returns (bool) {
        if (t.code.length == 0) {
            return true;
        } else {
            return inner(t);
        }
    }

    /// @custom:ensures __staticcalls[t] == old(__staticcalls[t]) + 1
    function inner(address t) internal view returns (bool ok) {
        return IPing(t).ping();
    }

    /// @custom:succeeds-if true
    /// @custom:ensures result == x + 1
    function sameName(uint256 x) internal pure returns (uint256 result) {
        unchecked {
            result = x + 1;
        }
    }
}

contract Host {
    /// @custom:ensures old(t.code.length) != 0 ==> __staticcalls[t] == old(__staticcalls[t])
    function proveZeroStaticcalls(address t) external view returns (bool) {
        return Lib.outer(t); // expect-fail
    }

    /// @custom:ensures old(t.code.length) != 0 ==> __staticcalls[t] == old(__staticcalls[t]) + 1
    function proveOneStaticcall(address t) external view returns (bool) {
        return Lib.outer(t);
    }

    /// @custom:succeeds-if msg.value == 0
    /// @custom:ensures result == x + 1
    function sameName(uint256 x) external pure returns (uint256 result) {
        return Lib.sameName(x);
    }
}

/// @custom:invariant x >= 1
contract InvariantHost {
    uint256 public x;

    constructor() {
        x = 1;
    }

    function badNestedReadOnly(address t) external returns (bool ok) {
        x = 0;
        ok = Lib.outer(t); // expect-fail
        x = 1;
    }
}
