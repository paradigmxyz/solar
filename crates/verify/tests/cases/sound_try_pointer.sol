pragma solidity ^0.8.20;

contract TryPointer {
    struct S {
        uint256 x;
    }

    mapping(uint256 => S) m;

    function _get(uint256 key) internal view returns (S storage r) {
        r = m[key];
    }

    function ping(uint256 v) external pure returns (uint256) {
        return v;
    }

    /// Both live branches leave p pointing at the same storage location.
    /// @custom:requires m[0].x == 0 && m[1].x == 0
    /// @custom:ensures m[1].x == 5 && m[0].x == 0
    function ok_try_rebind_same() external {
        S storage p = _get(0);
        try this.ping(1) returns (uint256) {
            p = _get(1);
        } catch {
            p = _get(1);
        }
        p.x = 5;
    }

    /// A success clause that rebinds p while a catch leaves it at m[0] is refused, never
    /// silently joined at the old target.
    // expect: storage pointer pointed at different locations on the branches of a `try`
    /// @custom:ensures m[1].x == 5
    function bad_try_rebind_differs() external {
        S storage p = _get(0);
        try this.ping(1) returns (uint256) {
            p = _get(1);
        } catch {}
        p.x = 5;
    }
}
