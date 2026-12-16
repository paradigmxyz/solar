// A spec that does not parse leaves what its function promises unknown: nothing in the file is
// verified, and every function's --json row is unsupported, naming the spec error, as valid JSON
// whatever the error's text holds (a tab).
pragma solidity ^0.8.0;

contract C {
    /// @custom:ensures 1 +
    function unparsed() public pure {}

    /// @custom:ensures 1	+
    function tabbed() public pure {}

    function other() public pure {}
}
