pragma solidity ^0.8.20;
// do-while: the body runs once before the condition is tested; the rest of the loop is cut at
// its head like a while loop.
contract DoWhile {
    /// @custom:ensures r == 42
    function ok_continue() external pure returns (uint256 r) {
        uint256 i = 0;
        do {
            if (i > 0) return 0;
            i++;
            continue;
        } while (false);
        return 42;
    }

    /// @custom:ensures r == 0
    function bad_continue() external pure returns (uint256 r) {
        uint256 i = 0;
        do {
            if (i > 0) return 0;
            i++;
            continue;
        } while (false);
        return 42;
    }

    /// @custom:ensures r == 1
    function ok_runs_once(bool c) external pure returns (uint256 r) {
        do {
            r += 1;
        } while (c && r < 1);
    }

    /// @custom:ensures r == 0
    function bad_runs_once(bool c) external pure returns (uint256 r) {
        do {
            r += 1;
        } while (c && r < 1);
    }

    /// @custom:ensures r == n || (n == 0 && r == 1)
    function ok_count(uint256 n) external pure returns (uint256 r) {
        require(n < 1000);
        do {
            r += 1;
        } while (r < n);
    }

    /// @custom:ensures r == n
    function bad_count(uint256 n) external pure returns (uint256 r) {
        require(n < 1000);
        do {
            r += 1;
        } while (r < n);
    }

    /// @custom:ensures r == 5
    function ok_break() external pure returns (uint256 r) {
        do {
            r += 1;
            if (r == 5) break;
        } while (true);
    }

    /// @custom:ensures r == 6
    function bad_break() external pure returns (uint256 r) {
        do {
            r += 1;
            if (r == 5) break;
        } while (true);
    }
}
