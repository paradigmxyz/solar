// A token the lexer rejects in a spec (here `#`) makes the spec an error: nothing in the file is
// verified, and no spec but the one written is proved.
pragma solidity ^0.8.0;

contract L {
    /// @custom:ensures result == x #
    function bad_token(uint8 x) public pure returns (uint256 result) {
        result = x;
    }
}
