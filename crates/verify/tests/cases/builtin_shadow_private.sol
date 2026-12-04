// A private function of a base is out of scope in a derived contract: a call there of a global's
// name means the global. In HIR mode the call runs the builtin; name mode, which cannot tell the
// two apart, refuses it.
pragma solidity ^0.8.0;

contract Base {
    uint256 internal x;

    function require(bool) private {
        x = 1;
    }
}

contract PrivateShadow is Base {
    function bad_assert() public {
        x = 0;
        require(true);
        assert(x == 1);
    }

    /// @custom:succeeds-if true
    function bad_require_false() public pure {
        require(false);
    }
}
