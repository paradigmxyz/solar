pragma solidity ^0.8.0;

// The arguments and returns of a call to an interface function bind to its parameters and
// results as other bindings do: a value holding a real only by converting an integer, so a
// mapping to reals passed where an interface takes an array of integers is refused.
interface SpecReader {
    /// @custom:ensures result == xs[0]
    function read(uint256[] calldata xs) external view returns (uint256);
}

/// @custom:ghost mapping(uint256 => real) fractions
contract RealBindInterface {
    SpecReader reader;

    /// @custom:ensures reader.read(fractions) == 0 && result == 1
    function bad_interface_arg() external view returns (uint256) {
        /// @custom:ghost fractions[0] = real(1) / 2
        uint256 marker;
        return 0;
    }

    /// @custom:ensures result == 1
    function bad_result() external view returns (uint256) {
        /// @custom:ghost fractions[0] = real(1) / 2
        uint256 marker;
        return 0;
    }
}
