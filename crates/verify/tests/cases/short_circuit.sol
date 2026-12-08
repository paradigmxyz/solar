// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// The right operand of `&&` and `||` runs only where the left one leaves the result open, so
// everything it does happens on those paths alone: the calls the counters record, the state a
// call that may reenter changes, the wei it sends, and the writes of the code it runs.
interface IT {
    function paused() external view returns (bool);
    function poke() external returns (bool);
    function pay() external payable returns (bool);
}

contract Made {}

/// @custom:ghost uint256 seen
contract ShortCircuit {
    uint256 public x;

    // ---- call counters

    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    /// @custom:ensures !c ==> !r
    function ok_andView(IT t, bool c) external view returns (bool r) {
        r = c && t.paused();
    }

    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_andView(IT t, bool c) external view returns (bool r) {
        r = c && t.paused();
    }

    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_andViewAlways(IT t, bool c) external view returns (bool r) {
        r = c && t.paused();
    }

    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    /// @custom:ensures c ==> r
    function ok_orView(IT t, bool c) external view returns (bool r) {
        r = c || t.paused();
    }

    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_orView(IT t, bool c) external view returns (bool r) {
        r = c || t.paused();
    }

    /// @custom:ensures c ==> __calls[address(t)] == old(__calls[address(t)]) + 1
    /// @custom:ensures !c ==> forall address a :: __calls[a] == old(__calls[a])
    function ok_andCall(IT t, bool c) external returns (bool r) {
        r = c && t.poke();
    }

    /// @custom:ensures !c ==> __calls[address(t)] == old(__calls[address(t)]) + 1
    function bad_andCall(IT t, bool c) external returns (bool r) {
        r = c && t.poke();
    }

    /// @custom:ensures c ==> forall address a :: __calls[a] == old(__calls[a])
    /// @custom:ensures !c ==> __calls[address(t)] == old(__calls[address(t)]) + 1
    function ok_orCall(IT t, bool c) external returns (bool r) {
        r = c || t.poke();
    }

    /// @custom:ensures __calls[address(t)] == old(__calls[address(t)]) + 1
    function bad_orCall(IT t, bool c) external returns (bool r) {
        r = c || t.poke();
    }

    /// @custom:ensures (c && v != 0) ==> __valuecalls[address(t)] == old(__valuecalls[address(t)]) + 1
    /// @custom:ensures !c ==> forall address a :: __valuecalls[a] == old(__valuecalls[a])
    /// @custom:ensures !c ==> address(this).balance == old(address(this).balance)
    function ok_andValue(IT t, bool c, uint256 v) external returns (bool r) {
        r = c && t.pay{value: v}();
    }

    /// @custom:ensures v != 0 ==> __valuecalls[address(t)] == old(__valuecalls[address(t)]) + 1
    function bad_andValue(IT t, bool c, uint256 v) external returns (bool r) {
        r = c && t.pay{value: v}();
    }

    /// @custom:ensures !c ==> address(this).balance == old(address(this).balance)
    /// @custom:ensures !c ==> __calls[to] == old(__calls[to])
    function ok_andSend(address payable to, bool c, uint256 v) external returns (bool r) {
        r = c && to.send(v);
    }

    /// @custom:ensures __calls[to] == old(__calls[to]) + 1
    function bad_andSend(address payable to, bool c, uint256 v) external returns (bool r) {
        r = c && to.send(v);
    }

    /// @custom:ensures c ==> __delegatecalls[to] == old(__delegatecalls[to]) + 1
    /// @custom:ensures !c ==> __delegatecalls[to] == old(__delegatecalls[to])
    function ok_andDelegate(address to, bool c) external returns (bool r) {
        r = c && run(to);
    }

    /// @custom:ensures __delegatecalls[to] == old(__delegatecalls[to]) + 1
    function bad_andDelegate(address to, bool c) external returns (bool r) {
        r = c && run(to);
    }

    function run(address to) internal returns (bool ok) {
        (ok,) = to.delegatecall('');
    }

    // ---- nested and combined forms

    /// @custom:ensures (a && !b) ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures (!a || b) ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    function ok_nested(IT t, bool a, bool b) external view returns (bool r) {
        r = a && (b || t.paused());
    }

    /// @custom:ensures a ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_nested(IT t, bool a, bool b) external view returns (bool r) {
        r = a && (b || t.paused());
    }

    /// @custom:ensures (a || b) ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    /// @custom:ensures (!a && !b) ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function ok_chain(IT t, bool a, bool b) external view returns (bool r) {
        r = a || b || t.paused();
    }

    /// @custom:ensures !a ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_chain(IT t, bool a, bool b) external view returns (bool r) {
        r = a || b || t.paused();
    }

    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    /// @custom:ensures !c ==> r
    function ok_negated(IT t, bool c) external view returns (bool r) {
        r = !(c && t.paused());
    }

    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_negated(IT t, bool c) external view returns (bool r) {
        r = !(c && t.paused());
    }

    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures __staticcalls[address(u)] <= old(__staticcalls[address(u)]) + 1
    function ok_bothCalls(IT t, IT u) external view returns (bool r) {
        require(t != u);
        r = t.paused() && u.paused();
    }

    /// @custom:ensures __staticcalls[address(u)] == old(__staticcalls[address(u)]) + 1
    function bad_bothCalls(IT t, IT u) external view returns (bool r) {
        require(t != u);
        r = t.paused() && u.paused();
    }

    /// @custom:ensures (c && !d) ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 2
    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures (c && d) ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    function ok_ternaryMix(IT t, bool c, bool d) external view returns (bool r) {
        r = c ? (d || (t.paused() && t.paused())) : (t.paused() || d);
        require(r);
    }

    // ---- where the condition stands

    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures !c ==> x == old(x)
    function ok_ifAnd(IT t, bool c) external {
        if (c && t.paused()) x = 1;
    }

    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_ifAnd(IT t, bool c) external {
        if (c && t.paused()) x = 1;
    }

    // No call at all below the threshold, and so nothing a call could have changed.
    /// @custom:ensures pending < old(x) ==> forall address a :: __calls[a] == old(__calls[a])
    /// @custom:ensures pending < old(x) ==> forall address a :: __staticcalls[a] == old(__staticcalls[a])
    /// @custom:ensures pending < old(x) ==> x == old(x)
    function ok_pauseAbove(IT t, uint256 pending) external {
        if (pending >= x && !t.paused()) t.poke();
    }

    /// @custom:ensures forall address a :: __staticcalls[a] == old(__staticcalls[a])
    function bad_pauseAbove(IT t, uint256 pending) external {
        if (pending >= x && !t.paused()) t.poke();
    }

    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    /// @custom:ensures c ==> x == 1
    function ok_ifOr(IT t, bool c) external {
        if (c || t.paused()) x = 1;
    }

    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_ifOr(IT t, bool c) external {
        if (c || t.paused()) x = 1;
    }

    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function ok_requireOr(IT t, bool c) external view {
        require(c || t.paused());
    }

    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_requireOr(IT t, bool c) external view {
        require(c || t.paused());
    }

    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures c
    function ok_requireAnd(IT t, bool c) external view {
        require(c && t.paused());
    }

    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function ok_returnAnd(IT t, bool c) external view returns (bool) {
        return c && t.paused();
    }

    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_returnAnd(IT t, bool c) external view returns (bool) {
        return c && t.paused();
    }

    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    function ok_ternaryCond(IT t, bool c) external view returns (uint256 r) {
        r = (c && t.paused()) ? 1 : 2;
    }

    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_ternaryCond(IT t, bool c) external view returns (uint256 r) {
        r = (c && t.paused()) ? 1 : 2;
    }

    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    function ok_argument(IT t, bool c) external view returns (bool r) {
        r = id(c && t.paused());
    }

    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_argument(IT t, bool c) external view returns (bool r) {
        r = id(c && t.paused());
    }

    function id(bool b) internal pure returns (bool) {
        return b;
    }

    modifier unlessPaused(IT t, bool c) {
        require(!(c && t.paused()));
        _;
    }

    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)])
    /// @custom:ensures c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function ok_modifier(IT t, bool c) external unlessPaused(t, c) {
        x = 1;
    }

    /// @custom:ensures __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_modifier(IT t, bool c) external unlessPaused(t, c) {
        x = 1;
    }

    /// @custom:ensures !c ==> __staticcalls[address(t)] == old(__staticcalls[address(t)]) + 1
    function bad_whileGuard(IT t, bool c) external view {
        while (c && t.paused()) {
            break;
        }
    }

    // ---- the other effects of the skipped operand

    /// @custom:ensures !c ==> x == old(x)
    function ok_andHavoc(IT t, bool c) external returns (bool r) {
        r = c && t.poke();
    }

    /// @custom:ensures x == old(x)
    function bad_andHavoc(IT t, bool c) external returns (bool r) {
        r = c && t.poke();
    }

    /// @custom:ensures c ==> x == old(x)
    function ok_orHavoc(IT t, bool c) external returns (bool r) {
        r = c || t.poke();
    }

    /// @custom:ensures !c ==> x == old(x)
    function bad_orHavoc(IT t, bool c) external returns (bool r) {
        r = c || t.poke();
    }

    function bump() internal returns (bool) {
        x += 1;
        return true;
    }

    /// @custom:ensures c ==> x == old(x) + 1
    /// @custom:ensures !c ==> x == old(x)
    function ok_andWrite(bool c) external returns (bool r) {
        r = c && bump();
    }

    /// @custom:ensures x == old(x) + 1
    function bad_andWrite(bool c) external returns (bool r) {
        r = c && bump();
    }

    /// @custom:ensures x == old(x)
    function bad_andWriteNever(bool c) external returns (bool r) {
        r = c && bump();
    }

    /// @custom:ensures (a && b) ==> x == old(x) + 2
    /// @custom:ensures (a && !b) ==> x == old(x) + 1
    /// @custom:ensures !a ==> x == old(x)
    function ok_twoWrites(bool a, bool b) external returns (bool r) {
        r = a && bump() && b && bump();
    }

    /// @custom:ensures a ==> x == old(x) + 2
    function bad_twoWrites(bool a, bool b) external returns (bool r) {
        r = a && bump() && b && bump();
    }

    function note() internal returns (bool) {
        /// @custom:ghost seen = seen + 1
        x = x;
        return true;
    }

    /// @custom:ensures c ==> seen == old(seen) + 1
    /// @custom:ensures !c ==> seen == old(seen)
    function ok_andGhost(bool c) external returns (bool r) {
        r = c && note();
    }

    /// @custom:ensures seen == old(seen) + 1
    function bad_andGhost(bool c) external returns (bool r) {
        r = c && note();
    }

    /// @custom:ensures !c ==> forall address a :: __created[a] == old(__created[a])
    function ok_andCreate(bool c) external returns (bool r) {
        r = c && address(new Made()) != address(0);
    }

    /// @custom:ensures forall address a :: __created[a] == old(__created[a])
    function bad_andCreate(bool c) external returns (bool r) {
        r = c && address(new Made()) != address(0);
    }

    /// @custom:ensures c ==> y == 0
    /// @custom:ensures !c ==> y == 5
    function ok_orAssign(bool c) external pure returns (uint256 y) {
        bool r = c || (y = 5) > 0;
        assert(r);
    }

    /// @custom:ensures y == 5
    function bad_orAssign(bool c) external pure returns (uint256 y) {
        bool r = c || (y = 5) > 0;
        assert(r);
    }

    /// @custom:ensures c ==> y == 1
    /// @custom:ensures !c ==> y == 0
    function ok_andIncrement(bool c) external pure returns (uint256 y) {
        if (c && y++ == 0) return y;
    }

    /// @custom:ensures y == 1
    function bad_andIncrement(bool c) external pure returns (uint256 y) {
        if (c && y++ == 0) return y;
    }

    function fill(uint256[] memory a) internal pure returns (bool) {
        a[0] = 7;
        return true;
    }

    /// @custom:ensures c ==> y == 7
    /// @custom:ensures !c ==> y == 0
    function ok_andMemory(bool c) external pure returns (uint256 y) {
        uint256[] memory a = new uint256[](1);
        bool r = c && fill(a);
        y = a[0];
        assert(r == c);
    }

    /// @custom:ensures y == 7
    function bad_andMemory(bool c) external pure returns (uint256 y) {
        uint256[] memory a = new uint256[](1);
        bool r = c && fill(a);
        y = a[0];
    }

    function fail() internal pure returns (bool) {
        revert();
    }

    // A revert of the right operand is the path's, too.
    /// @custom:ensures !c
    function ok_andRevert(bool c) external pure returns (bool r) {
        r = c && fail();
    }

    /// @custom:ensures false
    function bad_andRevert(bool c) external pure returns (bool r) {
        r = c && fail();
    }
}
