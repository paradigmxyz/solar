// A function's modifier arguments run before its body: a proof that uses a contract reached
// through them reaches that proof too, so a cycle through a modifier argument is no proof: the
// callee, whose own proof would assume the caller's contract, fails. The caller may rely on it.
pragma solidity ^0.8.0;

library CircleModArg {
    modifier pass(uint256 y) {
        _;
    }

    /// @custom:succeeds-if true
    /// @custom:ensures result == 0
    /// @custom:ensures result == 1
    function outer(uint256 x) internal pure pass(bad_inner(x)) returns (uint256 result) {
        result = 0;
        return result;
    }

    /// @custom:succeeds-if true
    /// @custom:ensures outer(x) == outer(x)
    /// @custom:ensures result == 0
    /// @custom:ensures result == 1
    function bad_inner(uint256 x) internal pure returns (uint256 result) {
        result = 0;
        return result;
    }
}
