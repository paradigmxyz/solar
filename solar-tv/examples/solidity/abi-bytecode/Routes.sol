contract Routes {
    function echo(bool flag, uint256 word) external pure returns (uint256) {
        if (!flag) revert();
        return word;
    }

    function plusOne(address owner) external payable returns (uint256) {
        unchecked { return uint256(uint160(owner)) + 1; }
    }
}
