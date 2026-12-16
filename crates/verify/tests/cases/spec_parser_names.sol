// The spec parser's own names (`__q0` for a quantifier, `__implies`) may not be written in a
// spec: the spec is an error of the file, not run as a quantifier never written.
pragma solidity ^0.8.0;

contract C {
    /// @custom:ensures __q0(1)
    function raw_quant() public pure {}

    /// @custom:ensures __implies(true, false)
    function raw_implies() public pure {}
}
