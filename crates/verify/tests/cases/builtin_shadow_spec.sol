// A spec's call of a global's name the code declares, and a struct constructor of such a name,
// get no builtin meaning: which declaration the call means is not known, so it is refused.
pragma solidity ^0.8.0;

contract SpecAddmod {
    function addmod(uint256, uint256, uint256) internal pure returns (uint256) {
        return 0;
    }

    /// @custom:ensures addmod(1, 1, 3) == 2
    function bad_spec() public pure {}

    function bad_code() public pure {
        assert(addmod(1, 1, 3) == 2);
    }
}
