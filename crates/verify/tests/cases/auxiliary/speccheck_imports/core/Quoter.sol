pragma solidity ^0.8.20;

interface IQuoter {
    /// @custom:ensures result == amount / 2
    function ok_quote(uint256 amount) external view returns (uint256 result);

    /// @custom:requires amount < 2 ** 128
    /// @custom:ensures result <= amount
    function bad_quote(uint256 amount) external view returns (uint256 result);
}
