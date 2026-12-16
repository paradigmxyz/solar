pragma solidity ^0.8.20;

contract TryArgs {
    uint256 x;

    function f(uint256 v) external view returns (uint256) {
        return v;
    }

    function pick() internal returns (TryArgs) {
        x += 1;
        return this;
    }

    /// Evaluating the call's argument is the caller's work: its write stays on catch paths too.
    /// @custom:ensures x == 1
    function ok_try_arg() external returns (uint256 r) {
        x = 0;
        try this.f((x += 1)) returns (uint256 v) {
            r = v;
        } catch {
            r = x;
        }
    }

    /// The receiver, call options and arguments run in the caller too.
    /// @custom:ensures x == 3
    function ok_try_receiver_options() external returns (uint256 r) {
        x = 0;
        try pick().f{gas: (x += 1)}((x += 1)) returns (uint256 v) {
            r = v;
        } catch {
            r = x;
        }
    }
}
