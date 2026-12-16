pragma solidity ^0.8.20;

contract ShortCircuit {
    uint256 x;

    /// When c is false the RHS write does not run, so x stays 0.
    /// @custom:requires x == 0
    /// @custom:ensures x == 5
    function bad_and_storage(bool c) external {
        c && ((x = 5) == 5);
    }

    /// @custom:requires x == 0
    /// @custom:ensures x == (c ? 5 : 0)
    function ok_and_storage(bool c) external {
        c && ((x = 5) == 5);
    }

    /// When c is true the RHS write does not run, so x stays 0.
    /// @custom:requires x == 0
    /// @custom:ensures x == 5
    function bad_or_storage(bool c) external {
        c || ((x = 5) == 5);
    }

    /// @custom:requires x == 0
    /// @custom:ensures x == (c ? 0 : 5)
    function ok_or_storage(bool c) external {
        c || ((x = 5) == 5);
    }

    /// @custom:ensures r == 5
    function bad_and_local(bool c) external pure returns (uint256 r) {
        r = 0;
        c && ((r = 5) > 0);
    }

    /// @custom:ensures r == (c ? 5 : 0)
    function ok_and_local(bool c) external pure returns (uint256 r) {
        r = 0;
        c && ((r = 5) > 0);
    }

    /// @custom:ensures r == 5
    function bad_or_local(bool c) external pure returns (uint256 r) {
        r = 0;
        c || ((r = 5) > 0);
    }

    /// @custom:ensures r == (c ? 0 : 5)
    function ok_or_local(bool c) external pure returns (uint256 r) {
        r = 0;
        c || ((r = 5) > 0);
    }
}
