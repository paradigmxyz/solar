pragma solidity ^0.8.0;

// A value holding a real binds where a value of another type goes (a helper's parameter or
// result) only by the implicit conversion of an integer to a real: a mapping to reals is no
// mapping to integers, and a real is no integer. Each bad_* is refused.
/// @custom:ghost mapping(uint256 => real) fractions
/// @custom:ghost real half
/// @custom:ghost uint256 integerGhost
contract RealBind {
    function read(mapping(uint256 => uint256) storage m) internal view returns (uint256) {
        return m[0];
    }

    function readStraight(mapping(uint256 => uint256) storage m) internal view returns (uint256) {
        uint256 localMarker;
        return m[0] + localMarker;
    }

    function id(uint256 x) internal pure returns (uint256) {
        return x;
    }

    /// @custom:ensures result == 1
    function bad_mapping_arg() external pure returns (uint256) {
        /// @custom:ghost fractions[0] = real(1) / 2
        uint256 marker;
        /// @custom:ghost integerGhost = read(fractions)
        return 0;
    }

    /// @custom:ensures result == 1
    function bad_mapping_arg_straight() external pure returns (uint256) {
        /// @custom:ghost fractions[0] = real(1) / 2
        uint256 marker;
        /// @custom:ghost integerGhost = readStraight(fractions)
        return 0;
    }

    /// @custom:ensures integerGhost == 7
    function bad_real_arg() external {
        /// @custom:ghost half = real(1) / 2
        uint256 marker;
        /// @custom:ghost integerGhost = id(half)
        marker = 0;
    }
}
