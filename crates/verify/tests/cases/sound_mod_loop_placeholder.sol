pragma solidity ^0.8.20;
// A modifier that runs `_` inside a loop runs the body three times. Each run is a call of the
// body of its own, as the compiler (and solc's via-IR) lowers it: the return variable starts at
// zero every time, so `result` is 1, not the 3 of the legacy code generator.
contract ModLoopPlaceholder {
    modifier loop3() {
        for (uint256 i; i < 3; i++) {
            _;
        }
    }

    /// @custom:ensures result == 1
    function ok_loop() external pure loop3 returns (uint256 result) {
        result += 1;
    }

    /// @custom:ensures result == 3
    function bad_loop_legacy() external pure loop3 returns (uint256 result) {
        result += 1;
    }
}
