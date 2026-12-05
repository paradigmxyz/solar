// A library summary's own writes include whatever a delegatecall in it may do to this contract's
// storage, so no call-stable relation is assumed kept across it.
pragma solidity ^0.8.0;

library L {
    /// @custom:ensures true
    function run(address target) internal {
        (bool ok,) = target.delegatecall(abi.encodeWithSignature("poke()"));
        require(ok);
    }
}

/// @custom:call-stable x == old(x)
contract C {
    uint256 x;

    /// @custom:ensures x == old(x)
    function bad_library_delegate(address target) external {
        L.run(target);
    }
}
