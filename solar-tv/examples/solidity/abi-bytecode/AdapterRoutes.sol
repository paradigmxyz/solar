pragma solidity ^0.8.0;

contract AdapterRoutes {
    function echo(bool enabled, uint256 word) external pure returns (uint256) {
        if (!enabled) revert();
        return word;
    }

    function addressWord(address owner) external payable returns (uint256) {
        unchecked { return uint256(uint160(owner)) + 1; }
    }

    function difference(uint256 left, uint256 right) external pure returns (uint256) {
        unchecked { return left - right; }
    }

    function exclusive(uint256 left, uint256 right) external payable returns (uint256) {
        return left ^ right;
    }
}
