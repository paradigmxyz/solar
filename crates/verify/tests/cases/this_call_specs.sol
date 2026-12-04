pragma solidity ^0.8.20;
// A call to a function of this contract through `this`: its succeeds-if reads `msg.value` as
// what the call sends; one that reads state the call cannot see leaves the call free to revert.
contract ThisCalls {
    bool transient locked;

    modifier nonReentrant() {
        require(!locked, "Reentrancy attempt");
        locked = true;
        _;
        locked = false;
    }

    /// @custom:succeeds-if msg.value == 0
    function free() external payable {
        require(msg.value == 0);
    }

    /// @custom:succeeds-if msg.value == 0
    function ok_free() external {
        this.free();
    }

    /// @custom:succeeds-if msg.value == 1
    function bad_free_value() external payable {
        this.free{value: 1}();
    }

    /// @custom:succeeds-if msg.value == 0 && !reentrancy && !locked
    /// @custom:ensures !locked
    function ok_test(address a, bool reentrancy) public nonReentrant {
        if (reentrancy) this.ok_test(a, false);
    }

    // The inner call reverts: the lock is held.
    /// @custom:succeeds-if msg.value == 0 && !locked
    function bad_reenter(address a) public nonReentrant {
        this.ok_test(a, false);
    }
}
