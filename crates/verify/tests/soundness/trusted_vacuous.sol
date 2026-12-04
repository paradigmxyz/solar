// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// f is proved from t's contract, and t's body breaks it. t's spec check holds only because no
// sample satisfies its requires: a vacuous check discharges nothing, so f's counterexample rests
// on an unchecked trusted contract and is conditional, not a verifier false proof.
contract TrustedVacuous {
    /// @custom:trusted
    /// @custom:requires x == 123456789123456789123456789
    /// @custom:ensures result == 7
    function t(uint256 x) internal pure returns (uint256 result) {
        result = x;
    }

    /// @custom:ensures result == 7
    function f() external pure returns (uint256 result) {
        result = t(123456789123456789123456789);
    }
}
