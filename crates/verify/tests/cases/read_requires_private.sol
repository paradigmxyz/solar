// A base's hook names the base's private variable, which a derived contract's private
// variable of the same name does not hide: the hook is that of the base, in HIR mode.
pragma solidity ^0.8.0;

/// @custom:invariant ready
contract B {
    bool private ready = true;

    /// @custom:read-requires ready
    uint256 private v;

    function ok_get() public view returns (uint256) {
        return v;
    }
}

contract D is B {
    bool private ready;

    function ok_set() public {
        ready = false;
    }
}
