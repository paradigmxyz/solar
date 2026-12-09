// Ghost code evaluates the functions it calls as specs, where no termination measure is checked:
// a recursive function is refused there, a measure or not.
pragma solidity ^0.8.0;

library L {
    /// @custom:ensures result == 1
    /// @custom:decreases n
    function count(uint256 n) internal pure returns (uint256 result) {
        return n == 0 ? 1 : count(n - 1);
    }
}

/// @custom:ghost uint256 g
contract C {
    function bad_ghost_count() public {
        /// @custom:ghost g = L.count(2)
        uint256 x = 0;
    }
}
