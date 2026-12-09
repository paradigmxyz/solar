// A character outside ASCII in a spec is read as text, not split inside, and the token the lexer
// rejects makes the spec an error: nothing in the file is verified.
pragma solidity ^0.8.0;

contract L {
    /// @custom:ensures result == x ¤
    function bad_char(uint8 x) public pure returns (uint256 result) {
        result = x;
    }
}
