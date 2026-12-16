// A library's pure function named delegatecall says nothing of the delegatecall of an address,
// which runs other code on the storage of this contract: the call may write anything.
pragma solidity ^0.8.0;

library Decoy {
    function delegatecall(address, bytes memory) external pure returns (bool, bytes memory) {
        return (true, "");
    }
}

contract C {
    uint256 x;

    /// @custom:ensures x == old(x)
    function bad_direct(address target) external {
        (bool ok,) = target.delegatecall(abi.encodeWithSignature("poke()"));
        require(ok);
    }
}
