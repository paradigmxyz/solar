// A delegatecall runs arbitrary code in this contract's storage, not runs of its entry points, so
// it keeps no call-stable relation.
pragma solidity ^0.8.0;

/// @custom:call-stable x == old(x)
contract C {
    uint256 x;

    /// @custom:ensures x == old(x)
    function bad_delegate(address target) external {
        (bool ok,) = target.delegatecall(abi.encodeWithSignature("poke()"));
        require(ok);
    }
}
