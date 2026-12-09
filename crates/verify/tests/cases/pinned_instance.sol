// Calls to a contract instance a state variable pins at deployment (`Store s = new Store()`,
// never written again) run Store's code on Store's own storage. What that storage holds on entry,
// and after anything that may run outside code, is unknown.
contract Store {
    uint256 public x;
    uint256 y;

    function set(uint256 v) external {
        x = v;
    }

    function setY(uint256 v) external {
        y = v;
    }

    function getY() external view returns (uint256) {
        return y;
    }

    function inc() external returns (uint256) {
        x += 1;
        return x;
    }

    function guarded(uint256 v) external {
        require(v > 10);
        x = v;
    }

    function who() external view returns (address) {
        return msg.sender;
    }
}

contract Poker {
    function poke(Store s) external {
        s.set(99);
    }
}

interface IStore {
    function getY() external view returns (uint256);
}

contract User {
    Store s = new Store();
    Store t = new Store();
    // the same name as Store's `x`: a different variable
    uint256 public x;

    /// @custom:ensures r == v
    function ok_roundtrip(uint256 v) public returns (uint256 r) {
        s.set(v);
        r = s.x();
    }

    /// @custom:ensures r == v && x == old(x)
    function ok_no_alias(uint256 v) public returns (uint256 r) {
        s.set(v);
        r = s.x();
    }

    /// @custom:ensures r == a && q == b
    function ok_two_fields(uint256 a, uint256 b) public returns (uint256 r, uint256 q) {
        s.set(a);
        s.setY(b);
        r = s.x();
        q = s.getY();
    }

    /// @custom:ensures r == a
    function ok_two_instances(uint256 a, uint256 b) public returns (uint256 r) {
        s.set(a);
        t.set(b);
        r = s.x();
    }

    /// @custom:requires v < 100
    /// @custom:ensures r == v + 1
    function ok_inc(uint256 v) public returns (uint256 r) {
        s.set(v);
        r = s.inc();
    }

    /// @custom:ensures r == address(this)
    function ok_sender() public view returns (address r) {
        r = s.who();
    }

    /// @custom:ensures r == v && v > 10
    function ok_guarded(uint256 v) public returns (uint256 r) {
        s.guarded(v);
        r = s.x();
    }

    /// @custom:ensures r == v
    function ok_branches(uint256 v, bool b) public returns (uint256 r) {
        if (b) {
            s.set(v);
        } else {
            s.set(v);
            s.setY(v);
        }
        r = s.x();
    }

    // what Store holds on entry is any state of Store
    /// @custom:ensures r == 0
    function bad_entry_state() public view returns (uint256 r) {
        r = s.x();
    }

    /// @custom:ensures r == 5
    function bad_alias(uint256 v) public returns (uint256 r) {
        x = 5;
        s.set(v);
        r = s.x();
    }

    // outside code may call Store in between
    /// @custom:ensures r == v
    function bad_call_between(uint256 v, Poker p) public returns (uint256 r) {
        s.set(v);
        p.poke(s);
        r = s.x();
    }

    /// @custom:ensures r == v
    function bad_call_on_branch(uint256 v, bool b, Poker p) public returns (uint256 r) {
        s.set(v);
        if (b) {
            p.poke(s);
        }
        r = s.x();
    }

    function pokeVia(Poker p) internal {
        p.poke(s);
    }

    // the call in an inlined callee forgets Store's state for the caller too
    /// @custom:ensures r == v
    function bad_call_inlined(uint256 v, Poker p) public returns (uint256 r) {
        s.set(v);
        pokeVia(p);
        r = s.x();
    }

    /// @custom:ensures true
    function pokeSummarized(Poker p) internal {
        p.poke(s);
    }

    // a call replaced by its contract forgets it
    /// @custom:ensures r == v
    function bad_call_summarized(uint256 v, Poker p) public returns (uint256 r) {
        s.set(v);
        pokeSummarized(p);
        r = s.x();
    }

    // the loop head forgets what the body may write
    /// @custom:ensures r == v
    function bad_loop(uint256 v, uint256 n) public returns (uint256 r) {
        s.set(v);
        for (uint256 i = 0; i < n; i++) {
            s.set(i);
        }
        r = s.x();
    }

    // a view call of Store through another type sees the write
    /// @custom:ensures a == b
    function bad_view_after_write(uint256 v) public returns (uint256 a, uint256 b) {
        a = IStore(address(s)).getY();
        s.setY(v);
        b = IStore(address(s)).getY();
    }
}

// a variable some function writes holds any contract
contract Reassigned {
    Store s = new Store();

    function reset(Store n) external {
        s = n;
    }

    /// @custom:ensures r == v
    function bad_reassigned(uint256 v) public returns (uint256 r) {
        s.set(v);
        r = s.x();
    }
}

// delegated code may write any slot, the variable's included
contract Delegating {
    Store s = new Store();

    function run(address code, bytes calldata data) external {
        (bool ok, ) = code.delegatecall(data);
        require(ok);
    }

    /// @custom:ensures r == v
    function bad_delegating(uint256 v) public returns (uint256 r) {
        s.set(v);
        r = s.x();
    }
}

// a callee that calls out may be reentered and change its own state before it returns
contract Leaky {
    uint256 public x;

    function set(uint256 v, Poker p) external {
        x = v;
        p.poke(Store(address(this)));
    }
}

contract LeakyUser {
    Leaky l = new Leaky();

    /// @custom:ensures r == v
    function bad_leaky(uint256 v, Poker p) public returns (uint256 r) {
        l.set(v, p);
        r = l.x();
    }
}
