// A call of another overload of a function's name is no recursion: the measure is checked only at
// calls of the same declaration.
pragma solidity ^0.8.0;

library L {
    /// @custom:requires n < 100
    /// @custom:ensures result == 1
    /// @custom:decreases n
    function ok_f(uint256 n) internal pure returns (uint256 result) {
        return ok_f(int256(n));
    }

    /// @custom:requires n >= 0 && n < 100
    /// @custom:ensures result == 1
    /// @custom:decreases n
    function ok_f(int256 n) internal pure returns (uint256 result) {
        uint256 r = 1;
        return r;
    }
}
