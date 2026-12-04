contract WhileSum {
    /// @custom:ensures result + 1 >= n
    /// @custom:ensures result <= n
    function sum(uint256 n) external pure returns (uint256 s) {
        uint256 i = 0;
        /// @custom:invariant i <= n && (s + 1 == i || i == 0) && (s + 1 == i || s == 0)
        while (i < n) {
            s = i;
            i++;
        }
    }
}
