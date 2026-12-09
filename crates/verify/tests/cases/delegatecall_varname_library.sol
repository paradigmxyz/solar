// An address variable named like a library is that address: its delegatecall, with call options
// too, runs other code on the storage of this contract and may write anything.
pragma solidity ^0.8.0;

library Decoy {
    function delegatecall(address, bytes memory) external pure returns (bool, bytes memory) {
        return (true, "");
    }
}

library L {
    /// @custom:ensures true
    function run(address Decoy) internal {
        (bool ok,) = Decoy.delegatecall{gas: 100000}(abi.encodeWithSignature("poke()"));
        require(ok);
    }
}

/// @custom:call-stable x == old(x)
contract C {
    uint256 x;

    /// @custom:ensures x == old(x)
    function bad_library(address target) external {
        L.run(target);
    }
}
